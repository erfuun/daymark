//! The shell thread: tray icon, tray menu and global hotkey, on a dedicated thread with its own
//! Win32 message pump (see `spikes/tray-hotkey/FINDINGS.md` §3).
//!
//! The tray and hotkey handlers run inside `DispatchMessageW` on this thread; they only forward
//! a [`ShellEvent`] over an unbounded channel to a GPUI task. Commands from the UI (new tooltip,
//! new hotkey) go the other way: queued on a std channel, then a `WM_APP` thread message wakes
//! the loop.

use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, GetSystemMetrics, PeekMessageW, PostThreadMessageW,
    TranslateMessage, MSG, PM_NOREMOVE, SM_CXSMICON, WM_APP, WM_QUIT,
};

/// The hotkey used when the configured one cannot be parsed.
pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+Space";

/// Tooltip shown until the UI sets one.
const BASE_TOOLTIP: &str = "Daymark";

/// Longest tray tooltip Windows shows, in UTF-16 units (128 including the NUL).
const TOOLTIP_MAX: usize = 127;

/// Thread message telling the loop to drain the command queue.
const WM_SHELL_COMMAND: u32 = WM_APP + 1;

/// Longest [`HotkeyReply::wait`] waits for the shell thread to answer.
pub const HOTKEY_REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// The error [`HotkeyReply::wait`] returns when the shell thread did not answer in time.
pub const HOTKEY_BUSY: &str = "shell thread busy";

/// Resource id of the app icon: winresource's `set_icon` embeds it as "1" (`build.rs`).
const ICON_RESOURCE_ID: u16 = 1;
/// Fallback tray images: the simplified mark at 16 px and the full mark at 32 px.
const TRAY_16: &[u8] = include_bytes!("../assets/icons/tray-16.png");
const TRAY_32: &[u8] = include_bytes!("../assets/icons/tray-32.png");

/// Something the user did in the tray or with the hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEvent {
    /// The global hotkey was pressed.
    HotkeyCapture,
    /// Tray left click, tray menu "Open", or a second launch of the app.
    TrayOpen,
    /// Tray menu "Quick add".
    TrayQuickAdd,
    /// Tray menu "Quit".
    TrayQuit,
}

enum Command {
    SetTooltip(String),
    SetHotkey(String, mpsc::Sender<Result<(), String>>),
}

/// Controls the shell thread. Dropping it removes the tray icon and unregisters the hotkey.
pub struct ShellHandle {
    thread_id: u32,
    commands: mpsc::Sender<Command>,
    thread: Option<JoinHandle<()>>,
    startup_hotkey_error: Option<String>,
}

impl std::fmt::Debug for ShellHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellHandle")
            .field("thread_id", &self.thread_id)
            .field("startup_hotkey_error", &self.startup_hotkey_error)
            .finish_non_exhaustive()
    }
}

impl ShellHandle {
    /// Why no hotkey, or not the configured one, was active at startup. Not updated by
    /// [`ShellHandle::request_hotkey`], whose result the caller keeps instead.
    pub fn startup_hotkey_error(&self) -> Option<&str> {
        self.startup_hotkey_error.as_deref()
    }

    /// Sets the tray tooltip. A note is appended while no hotkey is active.
    // First caller: the board's tooltip counts (Task 14).
    #[allow(dead_code)]
    pub fn set_tooltip(&self, text: String) {
        self.send(Command::SetTooltip(text));
    }

    /// Asks the shell thread to replace the hotkey; on failure the old hotkey stays active.
    ///
    /// Returns at once. Call [`HotkeyReply::wait`] off the UI thread for the answer.
    pub fn request_hotkey(&self, hotkey: &str) -> HotkeyReply {
        let (tx, rx) = mpsc::channel();
        self.send(Command::SetHotkey(hotkey.to_string(), tx));
        HotkeyReply(rx)
    }

    /// Removes the tray icon, unregisters the hotkey and waits for the thread to end.
    pub fn shutdown(self) {
        drop(self);
    }

    fn send(&self, cmd: Command) {
        if self.commands.send(cmd).is_ok() {
            // SAFETY: posting to a thread id; fails harmlessly if the thread has ended.
            unsafe { PostThreadMessageW(self.thread_id, WM_SHELL_COMMAND, 0, 0) };
        }
    }
}

/// The pending answer to [`ShellHandle::request_hotkey`].
#[derive(Debug)]
pub struct HotkeyReply(mpsc::Receiver<Result<(), String>>);

impl HotkeyReply {
    /// Blocks for at most [`HOTKEY_REPLY_TIMEOUT`]; never call it on the UI thread.
    ///
    /// The shell thread cannot answer while the tray menu is open. On that timeout this returns
    /// `Err("shell thread busy")`, though the change may still be applied once the thread is
    /// free.
    pub fn wait(self) -> Result<(), String> {
        match self.0.recv_timeout(HOTKEY_REPLY_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(HOTKEY_BUSY.into()),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("the tray thread is not running".into())
            }
        }
    }
}

impl Drop for ShellHandle {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            // SAFETY: as in `send`.
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
            let _ = thread.join();
        }
    }
}

/// Starts the shell thread with the tray icon and registers `hotkey`.
///
/// Only a tray failure is an error. An unparseable `hotkey` falls back to [`DEFAULT_HOTKEY`];
/// if registration fails (another app owns the combo) the app runs without a hotkey. Either way
/// the reason is in [`ShellHandle::startup_hotkey_error`] and the tooltip notes it.
pub fn spawn_shell(
    hotkey: &str,
    tx: async_channel::Sender<ShellEvent>,
) -> Result<ShellHandle, String> {
    let (ready_tx, ready_rx) = mpsc::channel();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let hotkey = hotkey.to_string();
    let thread = std::thread::Builder::new()
        .name("shell".into())
        .spawn(move || shell_main(&hotkey, tx, cmd_rx, ready_tx))
        .map_err(|e| format!("could not spawn the tray thread: {e}"))?;
    let ready = ready_rx.recv();
    match ready {
        Ok(Ok((thread_id, startup_hotkey_error))) => Ok(ShellHandle {
            thread_id,
            commands: cmd_tx,
            thread: Some(thread),
            startup_hotkey_error,
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err("the tray thread exited during startup".into())
        }
    }
}

type Ready = Result<(u32, Option<String>), String>;

/// State owned by the shell thread.
struct Shell {
    tray: TrayIcon,
    manager: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
    base_tooltip: String,
}

impl Shell {
    fn apply_tooltip(&self) {
        let text = tooltip_text(&self.base_tooltip, self.current.is_some());
        if let Err(e) = self.tray.set_tooltip(Some(text)) {
            tracing::warn!("could not set the tray tooltip: {e}");
        }
    }

    fn set_hotkey(&mut self, wanted: &str) -> Result<(), String> {
        let key: HotKey = wanted
            .parse()
            .map_err(|e| format!("`{wanted}` is not a valid hotkey ({e})"))?;
        if self.current == Some(key) {
            return Ok(());
        }
        let manager = self
            .manager
            .as_ref()
            .ok_or("global hotkeys are unavailable on this system")?;
        // Register the new combo first, so a failure leaves the old one working.
        manager
            .register(key)
            .map_err(|e| registration_error(wanted, e))?;
        if let Some(old) = self.current.replace(key) {
            let _ = manager.unregister(old);
        }
        self.apply_tooltip();
        Ok(())
    }

    fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::SetTooltip(text) => {
                self.base_tooltip = text;
                self.apply_tooltip();
            }
            Command::SetHotkey(wanted, reply) => {
                let result = self.set_hotkey(&wanted);
                match &result {
                    Ok(()) => tracing::info!("hotkey changed to {wanted}"),
                    Err(e) => tracing::warn!("hotkey not changed: {e}"),
                }
                let _ = reply.send(result);
            }
        }
    }
}

fn shell_main(
    wanted: &str,
    tx: async_channel::Sender<ShellEvent>,
    commands: mpsc::Receiver<Command>,
    ready: mpsc::Sender<Ready>,
) {
    // SAFETY: plain Win32 calls on this thread. The peek creates the thread's message queue,
    // so `PostThreadMessageW` from the UI cannot fail for want of one.
    let thread_id = unsafe {
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };

    let tray = match build_tray(&tx) {
        Ok(tray) => tray,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    install_hotkey_handler(tx);

    let (label, key, mut error) = resolve_hotkey(wanted);
    let manager = match GlobalHotKeyManager::new() {
        Ok(m) => Some(m),
        Err(e) => {
            error = Some(format!("global hotkeys are unavailable: {e}"));
            None
        }
    };
    let mut current = None;
    if let Some(m) = &manager {
        match m.register(key) {
            Ok(()) => current = Some(key),
            Err(e) => {
                // Keep a fallback note ("`x` is not a valid hotkey; using ...") and add why
                // the fallback failed too.
                let why = registration_error(&label, e);
                error = Some(match error {
                    Some(prev) => format!("{prev}. {why}"),
                    None => why,
                });
            }
        }
    }
    match (&current, &error) {
        (Some(_), None) => tracing::info!("hotkey {label} registered"),
        (Some(_), Some(e)) => tracing::warn!("{e}"),
        (None, e) => tracing::warn!(
            "no hotkey active: {}",
            e.as_deref().unwrap_or("unknown reason")
        ),
    }

    let mut shell = Shell {
        tray,
        manager,
        current,
        base_tooltip: BASE_TOOLTIP.to_string(),
    };
    shell.apply_tooltip();
    let _ = ready.send(Ok((thread_id, error)));

    // SAFETY: the standard message loop. Thread messages have no window, so the command
    // wake-up is handled here rather than dispatched. The queue is drained after every
    // message, not only on the wake-up: the tray menu's modal loop drops thread messages, so a
    // command queued while the menu was open would otherwise wait for the next wake-up.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if !(msg.hwnd.is_null() && msg.message == WM_SHELL_COMMAND) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while let Ok(cmd) = commands.try_recv() {
                shell.handle(cmd);
            }
        }
    }

    if let (Some(m), Some(k)) = (&shell.manager, shell.current) {
        let _ = m.unregister(k);
    }
    // Dropping the tray removes the icon at once (no ghost icon until mouse-over).
    drop(shell);
    tracing::info!("tray thread stopped");
}

fn build_tray(tx: &async_channel::Sender<ShellEvent>) -> Result<TrayIcon, String> {
    let open = MenuItem::new("Open", true, None);
    let quick = MenuItem::new("Quick add", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &quick, &PredefinedMenuItem::separator(), &quit])
        .map_err(|e| format!("could not build the tray menu: {e}"))?;
    let (open_id, quick_id, quit_id) = (open.id().clone(), quick.id().clone(), quit.id().clone());

    let menu_tx = tx.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        let ev = if e.id == open_id {
            ShellEvent::TrayOpen
        } else if e.id == quick_id {
            ShellEvent::TrayQuickAdd
        } else if e.id == quit_id {
            ShellEvent::TrayQuit
        } else {
            return;
        };
        let _ = menu_tx.try_send(ev);
    })));

    let click_tx = tx.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = e
        {
            let _ = click_tx.try_send(ShellEvent::TrayOpen);
        }
    }));

    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(BASE_TOOLTIP)
        .with_icon(tray_icon()?)
        .build()
        .map_err(|e| format!("could not create the tray icon: {e}"))
}

fn install_hotkey_handler(tx: async_channel::Sender<ShellEvent>) {
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        // Released fires too; only act on Pressed.
        if e.state == HotKeyState::Pressed {
            let _ = tx.try_send(ShellEvent::HotkeyCapture);
        }
    }));
}

/// The tray icon for the current DPI. Loaded from the `.ico` that `build.rs` embeds, at the
/// small-icon size, so Windows picks the matching entry: 16, 20 or 24 px (the simplified mark)
/// or 32 px and up (the full mark). The process is per-monitor DPI aware (gpui's manifest), so
/// the metric is the real one. Without the resource (some test builds) the tray PNGs are used.
fn tray_icon() -> Result<Icon, String> {
    // SAFETY: a plain metric query.
    let px = tray_icon_px(unsafe { GetSystemMetrics(SM_CXSMICON) });
    match Icon::from_resource(ICON_RESOURCE_ID, Some((px, px))) {
        Ok(icon) => Ok(icon),
        Err(e) => {
            tracing::warn!("tray icon resource not loaded ({e}); using the built-in PNG");
            let (rgba, w, h) = decode_png(fallback_png(px))?;
            Icon::from_rgba(rgba, w, h).map_err(|e| format!("bad tray icon: {e}"))
        }
    }
}

/// The small-icon size to request, from `GetSystemMetrics(SM_CXSMICON)` (0 on failure).
fn tray_icon_px(metric: i32) -> u32 {
    u32::try_from(metric)
        .ok()
        .filter(|&px| px > 0)
        .unwrap_or(16)
}

/// The fallback PNG for a small-icon size: the simplified mark up to 24 px, the full mark above.
fn fallback_png(px: u32) -> &'static [u8] {
    if px <= 24 {
        TRAY_16
    } else {
        TRAY_32
    }
}

/// Decodes an 8-bit RGBA PNG.
fn decode_png(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut reader = png::Decoder::new(bytes)
        .read_info()
        .map_err(|e| format!("bad tray icon PNG: {e}"))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("bad tray icon PNG: {e}"))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err("tray icon PNG must be 8-bit RGBA".into());
    }
    buf.truncate(info.buffer_size());
    Ok((buf, info.width, info.height))
}

/// A readable registration error for the Settings view.
fn registration_error(label: &str, e: global_hotkey::Error) -> String {
    match e {
        global_hotkey::Error::AlreadyRegistered(_) => {
            format!("{label} is already in use by another app")
        }
        other => format!("could not register {label}: {other}"),
    }
}

/// Parses `wanted`. An unparseable string falls back to [`DEFAULT_HOTKEY`]; the returned
/// message says so. Returns the label of the hotkey in use, the hotkey and that message.
fn resolve_hotkey(wanted: &str) -> (String, HotKey, Option<String>) {
    match wanted.parse::<HotKey>() {
        Ok(key) => (wanted.to_string(), key, None),
        Err(e) => {
            let key = DEFAULT_HOTKEY
                .parse()
                .expect("the default hotkey always parses");
            let msg = format!("`{wanted}` is not a valid hotkey ({e}); using {DEFAULT_HOTKEY}");
            (DEFAULT_HOTKEY.to_string(), key, Some(msg))
        }
    }
}

/// The tooltip shown on the tray icon: `base`, plus a note when no hotkey is active, cut to
/// what Windows displays.
fn tooltip_text(base: &str, hotkey_active: bool) -> String {
    const NOTE: &str = "\nNo hotkey active";
    let note = if hotkey_active { "" } else { NOTE };
    let room = TOOLTIP_MAX - note.encode_utf16().count();
    let mut out = String::new();
    let mut used = 0;
    for c in base.chars() {
        used += c.len_utf16();
        if used > room {
            break;
        }
        out.push(c);
    }
    out.push_str(note);
    out
}

#[cfg(test)]
mod tests {
    use global_hotkey::hotkey::{Code, Modifiers};

    use super::*;

    #[test]
    fn default_hotkey_parses() {
        let (label, key, err) = resolve_hotkey("Ctrl+Alt+Space");
        assert_eq!(label, "Ctrl+Alt+Space");
        assert_eq!(
            key,
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space)
        );
        assert_eq!(err, None);
    }

    #[test]
    fn custom_hotkey_parses() {
        let (label, key, err) = resolve_hotkey("Ctrl+Shift+D");
        assert_eq!(label, "Ctrl+Shift+D");
        assert_eq!(
            key,
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyD)
        );
        assert_eq!(err, None);
    }

    #[test]
    fn unparseable_hotkey_falls_back_to_default() {
        let (label, key, err) = resolve_hotkey("Ctrl+Banana");
        assert_eq!(label, DEFAULT_HOTKEY);
        assert_eq!(
            key,
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space)
        );
        let err = err.expect("fallback is reported");
        assert!(err.contains("Ctrl+Banana"), "{err}");
        assert!(err.contains(DEFAULT_HOTKEY), "{err}");
    }

    #[test]
    fn already_registered_reads_well() {
        let key = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space);
        assert_eq!(
            registration_error(
                "Ctrl+Alt+Space",
                global_hotkey::Error::AlreadyRegistered(key)
            ),
            "Ctrl+Alt+Space is already in use by another app"
        );
    }

    #[test]
    fn tray_pngs_decode_at_their_sizes() {
        for (png, size) in [(TRAY_16, 16), (TRAY_32, 32)] {
            let (rgba, w, h) = decode_png(png).unwrap();
            assert_eq!((w, h), (size, size));
            assert_eq!(rgba.len(), (size * size * 4) as usize);
        }
    }

    #[test]
    fn tray_icon_size_comes_from_the_metric() {
        assert_eq!(tray_icon_px(16), 16);
        assert_eq!(tray_icon_px(24), 24);
        assert_eq!(tray_icon_px(32), 32);
        assert_eq!(tray_icon_px(0), 16, "metric failed");
        assert_eq!(tray_icon_px(-1), 16);
    }

    #[test]
    fn fallback_uses_the_small_mark_up_to_24_px() {
        for px in [16, 20, 24] {
            assert!(fallback_png(px) == TRAY_16, "{px}");
        }
        for px in [32, 40] {
            assert!(fallback_png(px) == TRAY_32, "{px}");
        }
    }

    #[test]
    fn tooltip_notes_missing_hotkey() {
        assert_eq!(tooltip_text("Daymark", true), "Daymark");
        assert_eq!(tooltip_text("Daymark", false), "Daymark\nNo hotkey active");
    }

    #[test]
    fn tooltip_fits_the_tray_limit() {
        let long = "x".repeat(300);
        let t = tooltip_text(&long, false);
        assert!(t.encode_utf16().count() <= TOOLTIP_MAX);
        assert!(t.ends_with("No hotkey active"));
    }
}
