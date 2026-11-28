//! One Daymark per user session.
//!
//! The first instance owns the named mutex `Local\Daymark.SingleInstance` and creates the
//! auto-reset event `Local\Daymark.ShowWindow`. A second launch fails to take the mutex, opens
//! or creates the event, sets it and exits; a watcher thread in the first instance sees the
//! event and asks the UI to show the main window. An auto-reset event stays set until someone
//! waits on it, and a second launch that had to create the event keeps it open for a few
//! seconds, so a signal sent while the first instance is still starting is not lost.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, INFINITE,
    SYNCHRONIZATION_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

const MUTEX_NAME: &str = r"Local\Daymark.SingleInstance";
const SHOW_EVENT_NAME: &str = r"Local\Daymark.ShowWindow";

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Proof that this process is the only Daymark. Dropping it releases the mutex.
#[derive(Debug)]
pub struct InstanceGuard {
    mutex: HANDLE,
    event: HANDLE,
    event_name: String,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: both handles were returned by Create*W and are closed exactly once here.
        unsafe {
            if !self.event.is_null() {
                CloseHandle(self.event);
            }
            if !self.mutex.is_null() {
                CloseHandle(self.mutex);
            }
        }
    }
}

impl InstanceGuard {
    /// Calls `on_show` on a background thread each time another launch asks this instance to
    /// show itself.
    pub fn watch_show_requests(&self, on_show: impl Fn() + Send + 'static) -> Result<(), String> {
        let name = self.event_name.clone();
        std::thread::Builder::new()
            .name("instance-watch".into())
            .spawn(move || {
                // Its own handle, so the guard's handle can be closed independently.
                // SAFETY: plain Win32 calls on a handle owned by this thread.
                let event =
                    unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(&name).as_ptr()) };
                if event.is_null() {
                    tracing::warn!("could not open the show-window event");
                    return;
                }
                loop {
                    if unsafe { WaitForSingleObject(event, INFINITE) } != 0 {
                        tracing::warn!("waiting on the show-window event failed");
                        break;
                    }
                    on_show();
                }
                unsafe { CloseHandle(event) };
            })
            .map(|_| ())
            .map_err(|e| format!("could not spawn the instance watcher: {e}"))
    }
}

/// Takes the single-instance mutex. `None` means another Daymark is already running.
pub fn acquire_single_instance() -> Option<InstanceGuard> {
    acquire_named(MUTEX_NAME, SHOW_EVENT_NAME)
}

/// Asks the running instance to show its main window.
pub fn signal_running_instance() -> Result<(), String> {
    signal_named(SHOW_EVENT_NAME, STARTUP_HOLD)
}

/// How long a second launch keeps a show-window event it had to create itself, so a first
/// instance that is still starting can open it (a named event dies with its last handle).
const STARTUP_HOLD: Duration = Duration::from_secs(3);

fn acquire_named(mutex_name: &str, event_name: &str) -> Option<InstanceGuard> {
    // SAFETY: plain Win32 calls; names are NUL-terminated and outlive the calls.
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, wide(mutex_name).as_ptr());
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        if already {
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
            return None;
        }
        if mutex.is_null() {
            // Better to risk two instances than to refuse to start.
            tracing::warn!("could not create the single-instance mutex");
        }
        let event = CreateEventW(std::ptr::null(), 0, 0, wide(event_name).as_ptr());
        if event.is_null() {
            tracing::warn!("could not create the show-window event");
        }
        Some(InstanceGuard {
            mutex,
            event,
            event_name: event_name.to_string(),
        })
    }
}

fn signal_named(event_name: &str, hold: Duration) -> Result<(), String> {
    // SAFETY: plain Win32 calls; the handle is closed before returning.
    unsafe {
        // We were just launched by the user, so we may hand our foreground right to the first
        // instance; without it Windows may only flash its taskbar button.
        AllowSetForegroundWindow(ASFW_ANY);
        // Open-or-create: the first instance may hold the mutex but not have created the event
        // yet. The event is auto-reset, so it stays set until the watcher waits on it.
        let event = CreateEventW(std::ptr::null(), 0, 0, wide(event_name).as_ptr());
        if event.is_null() {
            return Err("could not open the show-window event".into());
        }
        let created = GetLastError() != ERROR_ALREADY_EXISTS;
        let ok = SetEvent(event) != 0;
        if ok && created {
            std::thread::sleep(hold);
        }
        CloseHandle(event);
        if ok {
            Ok(())
        } else {
            Err("could not signal the running instance".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    fn names(tag: &str) -> (String, String) {
        let id = std::process::id();
        (
            format!(r"Local\Daymark.Test.{tag}.{id}.Mutex"),
            format!(r"Local\Daymark.Test.{tag}.{id}.Event"),
        )
    }

    #[test]
    fn second_acquire_fails_until_the_first_is_dropped() {
        let (m, e) = names("acquire");
        let first = acquire_named(&m, &e).expect("first instance");
        assert!(acquire_named(&m, &e).is_none(), "second instance");
        drop(first);
        assert!(acquire_named(&m, &e).is_some(), "after the first exited");
    }

    #[test]
    fn signal_reaches_the_watcher() {
        let (m, e) = names("signal");
        let guard = acquire_named(&m, &e).unwrap();
        let (tx, rx) = mpsc::channel();
        guard
            .watch_show_requests(move || {
                let _ = tx.send(());
            })
            .unwrap();
        signal_named(&e, Duration::ZERO).unwrap();
        rx.recv_timeout(Duration::from_secs(5))
            .expect("first signal");
        signal_named(&e, Duration::ZERO).unwrap();
        rx.recv_timeout(Duration::from_secs(5))
            .expect("second signal");
    }

    #[test]
    fn signal_sent_before_the_event_exists_is_not_lost() {
        let (m, e) = names("early");
        let sender = {
            let e = e.clone();
            std::thread::spawn(move || signal_named(&e, Duration::from_secs(3)))
        };
        // The "first instance" finishes starting while the sender still holds the event.
        std::thread::sleep(Duration::from_millis(300));
        let guard = acquire_named(&m, &e).unwrap();
        let (tx, rx) = mpsc::channel();
        guard
            .watch_show_requests(move || {
                let _ = tx.send(());
            })
            .unwrap();
        rx.recv_timeout(Duration::from_secs(5))
            .expect("early signal delivered");
        sender.join().unwrap().unwrap();
    }
}
