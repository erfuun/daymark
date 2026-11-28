//! Win32 helpers for the app's windows.
//!
//! GPUI cannot hide a window on Windows (`spikes/tray-hotkey/FINDINGS.md` §4), so hide and show
//! go through `ShowWindow` on the window's HWND. The quick capture box also places itself and
//! takes the foreground here (see [`show_popup`]).
//!
//! The popup functions send messages to the window synchronously (size, DPI, activation).
//! GPUI handles those by updating the app, so call them only while the app is not borrowed:
//! from the body of a spawned task, never inside `cx.update` or an entity update.

use std::mem::size_of;

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SendInput, SetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowRect, IsIconic,
    IsWindow, IsWindowVisible, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW,
};

/// The HWND behind a GPUI window, or `None` off Windows' platform (GPUI's test platform).
pub fn hwnd_of(window: &Window) -> Option<HWND> {
    // UFCS: `Window` also has an inherent `window_handle()` returning `AnyWindowHandle`.
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

/// Whether the window is minimized (iconic). `false` off Windows' platform (GPUI's test
/// platform), where tests inject their own probe.
pub fn is_minimized(window: &Window) -> bool {
    // SAFETY: the HWND belongs to a live GPUI window on this thread; `IsIconic` only reads.
    hwnd_of(window).is_some_and(|hwnd| unsafe { IsIconic(hwnd) != 0 })
}

/// Hides the window (close to tray).
pub fn hide_window(window: &Window) {
    if let Some(hwnd) = hwnd_of(window) {
        // SAFETY: the HWND belongs to a live GPUI window on this thread.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

/// Shows a window hidden with [`hide_window`] (or minimized), brings it to the front and
/// repaints it.
pub fn show_window(window: &mut Window) {
    if let Some(hwnd) = hwnd_of(window) {
        // SAFETY: as in `hide_window`. A minimized window needs SW_RESTORE to come back.
        unsafe {
            ShowWindow(
                hwnd,
                if IsIconic(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            )
        };
    }
    window.activate_window();
    window.refresh();
}

/// The foreground window, if it is one the keyboard should go back to when the capture box
/// closes: visible, not `popup` itself, and not the taskbar, the tray or the desktop. After
/// tray menu, Quick add the foreground is usually the tray's own hidden window, which is
/// skipped too. With no such window the box is placed on the cursor's monitor.
pub fn previous_foreground(popup: HWND) -> Option<HWND> {
    // SAFETY: plain queries; every handle is checked by the calls that take it.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || hwnd == popup || IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        // The desktop (Progman, WorkerW) spans the whole virtual screen, so it says nothing
        // about which monitor the user is on.
        const SHELL_CLASSES: [&str; 6] = [
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "NotifyIconOverflowWindow",
            "TopLevelWindowForOverflowXamlIsland",
            "Progman",
            "WorkerW",
        ];
        if SHELL_CLASSES.contains(&class.as_str()) {
            return None;
        }
        // A visible window of this process (the main window) is fine to go back to.
        Some(hwnd)
    }
}

/// What [`show_popup`] achieved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupShown {
    /// The popup is the foreground window.
    pub foreground: bool,
    /// The popup has the keyboard focus.
    pub focused: bool,
    /// The plain `SetForegroundWindow` was refused and the Alt-tap fallback ran.
    pub used_alt_tap: bool,
}

/// Centres `hwnd` (a client area of `width` x `height` logical pixels) on the work area of the
/// monitor holding `anchor`, or the cursor when there is no anchor, keeps it topmost, shows it
/// and gives it the foreground and the keyboard.
///
/// GPUI's `activate_window` is not used: its first call applies the placement stored when the
/// hidden window was created, which centres the window on the primary monitor.
///
/// Foreground: Windows lets a process take the foreground when it received the last input
/// event. The hotkey press (taken by this process' shell thread) and a click on the tray menu
/// both count, so `SetForegroundWindow` normally succeeds from this thread. If it is refused,
/// this falls back to the trick GPUI's own `activate_window` uses: a synthetic Alt tap makes
/// this process the last to receive input, then it asks again.
pub fn show_popup(hwnd: HWND, width: f32, height: f32, anchor: Option<HWND>) -> PopupShown {
    // SAFETY: `hwnd` is a live window owned by this thread; the other calls are queries or
    // take handles Windows checks itself.
    unsafe {
        let monitor = match anchor {
            Some(anchor) => MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST),
            None => {
                let mut cursor = POINT { x: 0, y: 0 };
                GetCursorPos(&mut cursor);
                MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
            }
        };
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let work = if GetMonitorInfoW(monitor, &mut info) != 0 {
            Some(info.rcWork)
        } else {
            None
        };
        let (mut dpi, mut dpi_y) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) < 0 {
            dpi = 96;
        }

        // Move it while still hidden, so a DPI change happens out of sight. GPUI answers a
        // DPI change by applying the rect Windows suggests, so place it a second time: the
        // second call measures the frame again and undoes that resize.
        if let Some(work) = work {
            place(hwnd, work, width, height, dpi);
            place(hwnd, work, width, height, dpi);
        }
        let dpi_before_show = GetDpiForWindow(hwnd);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        // Windows may only switch a hidden window's DPI once it is shown.
        if let Some(work) = work {
            if GetDpiForWindow(hwnd) != dpi_before_show {
                place(hwnd, work, width, height, dpi);
            }
        }

        SetForegroundWindow(hwnd);
        let mut used_alt_tap = false;
        if GetForegroundWindow() != hwnd {
            used_alt_tap = true;
            alt_tap();
            SetForegroundWindow(hwnd);
        }
        SetFocus(hwnd);
        PopupShown {
            foreground: GetForegroundWindow() == hwnd,
            focused: GetFocus() == hwnd,
            used_alt_tap,
        }
    }
}

/// Hides the popup and gives the foreground back to `restore` if it still exists, is visible
/// and Windows did not already activate it.
pub fn hide_popup(hwnd: HWND, restore: Option<HWND>) {
    // SAFETY: as in `show_popup`. `restore` may be stale: `IsWindow` checks it first.
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
        if let Some(prev) = restore {
            if IsWindow(prev) != 0 && IsWindowVisible(prev) != 0 && GetForegroundWindow() != prev {
                SetForegroundWindow(prev);
            }
        }
    }
}

/// Sizes `hwnd`'s client area to `width` x `height` logical pixels at `dpi` and centres the
/// window in `work`, topmost, without showing or activating it.
///
/// # Safety
/// `hwnd` must be a live window owned by the calling thread.
unsafe fn place(hwnd: HWND, work: RECT, width: f32, height: f32, dpi: u32) {
    let scale = dpi as f32 / 96.;
    // The frame GPUI keeps around the client area (none for a popup, but measure it).
    let (mut outer, mut inner) = (zero_rect(), zero_rect());
    let (frame_w, frame_h) =
        if GetWindowRect(hwnd, &mut outer) != 0 && GetClientRect(hwnd, &mut inner) != 0 {
            (
                (outer.right - outer.left) - (inner.right - inner.left),
                (outer.bottom - outer.top) - (inner.bottom - inner.top),
            )
        } else {
            (0, 0)
        };
    let w = (width * scale).round() as i32 + frame_w;
    let h = (height * scale).round() as i32 + frame_h;
    let x = work.left + ((work.right - work.left) - w) / 2;
    let y = work.top + ((work.bottom - work.top) - h) / 2;
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
}

fn zero_rect() -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    }
}

/// A synthetic Alt press and release, as GPUI's `activate_window` sends.
fn alt_tap() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_MENU,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    // Press and release in one call, so nothing can come between them. The tap goes to the
    // current foreground app, which may see a bare Alt press (a menu bar can flash) before
    // the popup takes the foreground.
    let inputs = [key(0), key(KEYEVENTF_KEYUP)];
    // SAFETY: a valid array of keyboard inputs.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    if sent as usize != inputs.len() {
        tracing::warn!(
            "the Alt tap was blocked ({sent} of {} inputs sent)",
            inputs.len()
        );
    }
}
