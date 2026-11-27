//! THROWAWAY SPIKE (Task 1). Not production code.
//!
//! Proves on Windows: tray icon + menu and a global hotkey on a dedicated "shell"
//! thread with its own Win32 message pump, events forwarded into a GPUI foreground
//! task; close-to-tray; a quick-capture window (pre-created vs on-demand); a tokio
//! runtime bridged into GPUI tasks; clipboard + open-URL APIs.
//!
//! `cargo run`              interactive (tray menu, Ctrl+Alt+Space, buttons)
//! `cargo run -- --selftest` scripted run: drives everything it can, logs, exits.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use gpui::{
    prelude::*, px, size, App, AsyncApp, Bounds, ClipboardItem, Entity, QuitMode, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputState},
    v_flex, Root,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    VK_CONTROL, VK_F12, VK_MENU, VK_SHIFT, VK_SPACE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowRect, IsWindowVisible,
    PostMessageW, PostThreadMessageW, ShowWindow, TranslateMessage, MSG, SW_HIDE, SW_SHOW,
    WM_CLOSE, WM_QUIT,
};

// ---------------------------------------------------------------------------
// logging

static START: OnceLock<Instant> = OnceLock::new();

macro_rules! log {
    ($($t:tt)*) => {
        println!(
            "[{:>9.1}ms {:>8}] {}",
            START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0,
            std::thread::current().name().unwrap_or("?"),
            format!($($t)*)
        )
    };
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

// ---------------------------------------------------------------------------
// shell thread: tray + hotkey + Win32 message pump

#[derive(Debug, Clone, Copy, PartialEq)]
enum Combo {
    CtrlAltSpace,
    CtrlAltShiftF12,
}

#[derive(Debug)]
enum ShellEvent {
    Ready {
        thread_id: u32,
        tray: Result<(), String>,
        /// Which combo got registered, if any.
        hotkey: Option<Combo>,
        hotkey_error: Option<String>,
    },
    Hotkey {
        at: Instant,
    },
    MenuOpen,
    MenuQuickAdd,
    MenuQuit,
    TrayLeftClick,
    Exited,
}

fn make_icon() -> Icon {
    let (w, h) = (32u32, 32u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
            if dx * dx + dy * dy <= 14.0 * 14.0 {
                rgba.extend_from_slice(&[0xE8, 0x8A, 0x2E, 0xFF]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Icon::from_rgba(rgba, w, h).expect("icon")
}

fn spawn_shell(tx: Sender<ShellEvent>) {
    std::thread::Builder::new()
        .name("shell".into())
        .spawn(move || {
            let thread_id = unsafe { GetCurrentThreadId() };

            let open = MenuItem::new("Open", true, None);
            let quick = MenuItem::new("Quick add", true, None);
            let quit = MenuItem::new("Quit", true, None);
            let menu = Menu::new();
            menu.append_items(&[&open, &quick, &PredefinedMenuItem::separator(), &quit])
                .expect("menu items");
            let (open_id, quick_id, quit_id) =
                (open.id().clone(), quick.id().clone(), quit.id().clone());

            // Handlers run on this thread, inside DispatchMessageW. Forward and return.
            {
                let tx = tx.clone();
                MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
                    let ev = if e.id == open_id {
                        ShellEvent::MenuOpen
                    } else if e.id == quick_id {
                        ShellEvent::MenuQuickAdd
                    } else if e.id == quit_id {
                        ShellEvent::MenuQuit
                    } else {
                        return;
                    };
                    log!("menu event {:?}", e.id);
                    let _ = tx.try_send(ev);
                })));
            }
            {
                let tx = tx.clone();
                TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = e
                    {
                        let _ = tx.try_send(ShellEvent::TrayLeftClick);
                    }
                }));
            }
            {
                let tx = tx.clone();
                GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                    // Released fires too; only act on Pressed.
                    if e.state == HotKeyState::Pressed {
                        let _ = tx.try_send(ShellEvent::Hotkey { at: Instant::now() });
                    }
                }));
            }

            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip("Daymark")
                .with_icon(make_icon())
                .build();

            let manager = GlobalHotKeyManager::new().expect("GlobalHotKeyManager::new");
            let primary = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space);
            let fallback = HotKey::new(
                Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
                Code::F12,
            );
            let (hotkey, hotkey_error) = match manager.register(primary) {
                Ok(()) => (Some(Combo::CtrlAltSpace), None),
                Err(e) => match manager.register(fallback) {
                    Ok(()) => (
                        Some(Combo::CtrlAltShiftF12),
                        Some(format!("Ctrl+Alt+Space: {e}")),
                    ),
                    Err(e2) => (
                        None,
                        Some(format!("Ctrl+Alt+Space: {e}; Ctrl+Alt+Shift+F12: {e2}")),
                    ),
                },
            };

            let _ = tx.try_send(ShellEvent::Ready {
                thread_id,
                tray: tray.as_ref().map(|_| ()).map_err(|e| e.to_string()),
                hotkey,
                hotkey_error,
            });

            log!("entering GetMessageW loop");
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            log!("message loop ended (WM_QUIT); dropping tray + hotkeys");
            let _ = manager.unregister_all(&[primary, fallback]);
            drop(tray);
            drop(manager);
            let _ = tx.send_blocking(ShellEvent::Exited);
        })
        .expect("spawn shell thread");
}

// ---------------------------------------------------------------------------
// tokio runtime on its own thread

fn start_tokio() -> tokio::runtime::Handle {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("tokio-rt".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_time()
                .build()
                .expect("tokio runtime");
            tx.send(rt.handle().clone()).unwrap();
            rt.block_on(std::future::pending::<()>());
        })
        .expect("spawn tokio thread");
    rx.recv().unwrap()
}

// ---------------------------------------------------------------------------
// app state

#[derive(Clone, Copy, PartialEq, Debug)]
enum CloseMode {
    HideToTray,
    Destroy,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum CaptureMode {
    PreCreated,
    OnDemand,
}

#[derive(Clone)]
struct CaptureWin {
    handle: WindowHandle<Root>,
    view: Entity<CaptureView>,
    hwnd: isize,
    ever_shown: Rc<Cell<bool>>,
}

struct Shared {
    tokio: tokio::runtime::Handle,
    close_mode: Cell<CloseMode>,
    capture_mode: Cell<CaptureMode>,
    main: RefCell<Option<WindowHandle<Root>>>,
    main_hwnd: Cell<isize>,
    main_renders: Cell<u32>,
    should_close_calls: Cell<u32>,
    capture_pre: RefCell<Option<CaptureWin>>,
    capture_od: RefCell<Option<CaptureWin>>,
    /// (hotkey event -> render, SendInput -> render)
    last_latency: Cell<Option<(Duration, Option<Duration>)>>,
    sendinput_at: Cell<Option<Instant>>,
    hotkey_count: Cell<u32>,
    shell_thread: Cell<u32>,
    shell_ready: Cell<bool>,
    hotkey_combo: Cell<Option<Combo>>,
}

fn hwnd_of(window: &Window) -> HWND {
    match HasWindowHandle::window_handle(window)
        .expect("raw window handle")
        .as_raw()
    {
        RawWindowHandle::Win32(h) => h.hwnd.get() as HWND,
        other => panic!("not win32: {other:?}"),
    }
}

fn visible(hwnd: isize) -> bool {
    unsafe { IsWindowVisible(hwnd as HWND) != 0 }
}

fn foreground(hwnd: isize) -> bool {
    unsafe { GetForegroundWindow() as isize == hwnd }
}

// ---------------------------------------------------------------------------
// views

struct MainView {
    input: Entity<InputState>,
    shared: Rc<Shared>,
    status: SharedString,
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shared
            .main_renders
            .set(self.shared.main_renders.get() + 1);
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .child("Daymark spike - close (X) hides to tray")
            .child(Input::new(&self.input))
            .child(
                Button::new("tokio")
                    .primary()
                    .label("Run 1 s tokio job")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let (otx, orx) = tokio::sync::oneshot::channel();
                        this.shared.tokio.spawn(async move {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            let _ = otx.send(42u32);
                        });
                        this.status = "waiting for tokio...".into();
                        cx.notify();
                        let t0 = Instant::now();
                        cx.spawn(async move |this, cx| {
                            let v = orx.await;
                            let _ = this.update(cx, |this, cx| {
                                this.status =
                                    format!("tokio says {v:?} after {:.0} ms", ms(t0.elapsed()))
                                        .into();
                                cx.notify();
                            });
                        })
                        .detach();
                    })),
            )
            .child(
                Button::new("copy")
                    .label("Copy input to clipboard")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let text = this.input.read(cx).value().to_string();
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        this.status = format!("copied {text:?}").into();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("url")
                    .label("Open https://example.com")
                    .on_click(|_, _, cx| cx.open_url("https://example.com")),
            )
            .child(self.status.clone())
    }
}

struct CaptureView {
    input: Entity<InputState>,
    shared: Rc<Shared>,
    hwnd: isize,
    pending: Option<Instant>,
    label: &'static str,
}

impl Render for CaptureView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if let Some(hotkey_at) = self.pending.take() {
            let now = Instant::now();
            let from_hotkey = now - hotkey_at;
            let from_send = self.shared.sendinput_at.get().map(|t| now - t);
            log!(
                "capture[{}] first render after show: {:.1} ms from hotkey event, {} from SendInput (visible now: {})",
                self.label,
                ms(from_hotkey),
                from_send.map(|d| format!("{:.1} ms", ms(d))).unwrap_or("n/a".into()),
                visible(self.hwnd)
            );
            self.shared.last_latency.set(Some((from_hotkey, from_send)));
        }
        v_flex()
            .size_full()
            .p_3()
            .justify_center()
            .child(Input::new(&self.input))
    }
}

// ---------------------------------------------------------------------------
// window management

fn open_main(cx: &mut App, sh: &Rc<Shared>) {
    let bounds = Bounds::centered(None, size(px(520.), px(340.)), cx);
    let opts = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Daymark Desktop".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let sh2 = sh.clone();
    let handle = cx
        .open_window(opts, move |window, cx| {
            let sh3 = sh2.clone();
            window.on_window_should_close(cx, move |window, _cx| {
                sh3.should_close_calls.set(sh3.should_close_calls.get() + 1);
                match sh3.close_mode.get() {
                    CloseMode::HideToTray => {
                        unsafe { ShowWindow(hwnd_of(window), SW_HIDE) };
                        log!("main: should_close -> hidden (SW_HIDE), returning false");
                        false
                    }
                    CloseMode::Destroy => {
                        log!("main: should_close -> allowing close (fallback mode)");
                        true
                    }
                }
            });
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a task..."));
            let view = cx.new(|_| MainView {
                input,
                shared: sh2.clone(),
                status: "".into(),
            });
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("open main window");
    let hwnd = handle
        .update(cx, |_, window, _| hwnd_of(window) as isize)
        .unwrap();
    sh.main_hwnd.set(hwnd);
    *sh.main.borrow_mut() = Some(handle);
}

fn show_main(cx: &mut App, sh: &Rc<Shared>) {
    let existing = sh.main.borrow().clone();
    if let Some(h) = existing {
        let ok = h
            .update(cx, |_, window, _| {
                unsafe { ShowWindow(hwnd_of(window), SW_SHOW) };
                window.activate_window();
                window.refresh();
            })
            .is_ok();
        if ok {
            log!("main: re-shown (SW_SHOW + activate_window + refresh)");
            return;
        }
    }
    open_main(cx, sh);
    log!("main: window was gone; opened a new one");
}

fn create_capture(cx: &mut App, sh: &Rc<Shared>, show: bool, label: &'static str) -> CaptureWin {
    let bounds = Bounds::centered(None, size(px(560.), px(72.)), cx);
    let opts = WindowOptions {
        kind: WindowKind::PopUp, // WS_EX_TOPMOST | WS_EX_TOOLWINDOW on Windows
        show,
        focus: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let mut view_out = None;
    let sh2 = sh.clone();
    let handle = cx
        .open_window(opts, |window, cx| {
            let hwnd = hwnd_of(window) as isize;
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Quick add..."));
            let view = cx.new(|_| CaptureView {
                input,
                shared: sh2,
                hwnd,
                pending: None,
                label,
            });
            view_out = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("open capture window");
    let hwnd = handle
        .update(cx, |_, window, _| hwnd_of(window) as isize)
        .unwrap();
    CaptureWin {
        handle,
        view: view_out.unwrap(),
        hwnd,
        ever_shown: Rc::new(Cell::new(show)),
    }
}

fn focus_capture(cx: &mut App, cw: &CaptureWin) {
    let input = cw.view.read(cx).input.clone();
    let _ = cw.handle.update(cx, |_, window, cx| {
        input.update(cx, |s, cx| s.focus(window, cx));
    });
}

fn hide_capture(cx: &mut App, sh: &Rc<Shared>) {
    if let Some(cw) = sh.capture_pre.borrow().clone() {
        if visible(cw.hwnd) {
            unsafe { ShowWindow(cw.hwnd as HWND, SW_HIDE) };
        }
    }
    if let Some(cw) = sh.capture_od.borrow_mut().take() {
        let _ = cw.handle.update(cx, |_, window, _| window.remove_window());
    }
}

fn on_hotkey(cx: &mut App, sh: &Rc<Shared>, at: Instant) {
    sh.hotkey_count.set(sh.hotkey_count.get() + 1);
    log!(
        "hotkey -> GPUI task ({:.2} ms after shell thread saw it)",
        ms(at.elapsed())
    );
    match sh.capture_mode.get() {
        CaptureMode::PreCreated => {
            let cw = sh
                .capture_pre
                .borrow()
                .clone()
                .expect("pre-created capture");
            if visible(cw.hwnd) {
                unsafe { ShowWindow(cw.hwnd as HWND, SW_HIDE) }; // toggle
                return;
            }
            cw.view.update(cx, |v, _| v.pending = Some(at));
            let first = !cw.ever_shown.replace(true);
            let _ = cw.handle.update(cx, |_, window, _| {
                if !first {
                    // after our own SW_HIDE, activate_window() alone does not re-show
                    unsafe { ShowWindow(cw.hwnd as HWND, SW_SHOW) };
                }
                window.activate_window(); // first time: applies initial placement (show:false window)
                window.refresh();
            });
            focus_capture(cx, &cw);
        }
        CaptureMode::OnDemand => {
            if sh.capture_od.borrow().is_some() {
                hide_capture(cx, sh);
                return;
            }
            let t0 = Instant::now();
            let cw = create_capture(cx, sh, true, "on-demand");
            log!(
                "capture[on-demand] open_window took {:.1} ms",
                ms(t0.elapsed())
            );
            cw.view.update(cx, |v, _| v.pending = Some(at));
            let _ = cw.handle.update(cx, |_, window, _| {
                window.activate_window();
                window.refresh();
            });
            focus_capture(cx, &cw);
            *sh.capture_od.borrow_mut() = Some(cw);
        }
    }
}

fn run_event_loop(cx: &mut App, rx: Receiver<ShellEvent>, sh: Rc<Shared>) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Ok(ev) = rx.recv().await {
            match ev {
                ShellEvent::Ready {
                    thread_id,
                    tray,
                    hotkey,
                    hotkey_error,
                } => {
                    log!("shell ready: thread {thread_id}, tray {tray:?}, hotkey registered {hotkey:?}, errors {hotkey_error:?}");
                    sh.shell_thread.set(thread_id);
                    sh.hotkey_combo.set(hotkey);
                    sh.shell_ready.set(true);
                }
                ShellEvent::Hotkey { at } => cx.update(|cx| on_hotkey(cx, &sh, at)),
                ShellEvent::MenuQuickAdd => {
                    log!("menu: Quick add");
                    cx.update(|cx| on_hotkey(cx, &sh, Instant::now()))
                }
                ShellEvent::MenuOpen => {
                    log!("menu: Open");
                    cx.update(|cx| show_main(cx, &sh))
                }
                ShellEvent::TrayLeftClick => {
                    log!("tray: left click -> show main");
                    cx.update(|cx| show_main(cx, &sh))
                }
                ShellEvent::MenuQuit => {
                    log!("menu: Quit -> posting WM_QUIT to shell thread");
                    unsafe { PostThreadMessageW(sh.shell_thread.get(), WM_QUIT, 0, 0) };
                }
                ShellEvent::Exited => {
                    log!("shell exited -> cx.quit()");
                    cx.update(|cx| cx.quit());
                    break;
                }
            }
        }
    })
    .detach();
}

// ---------------------------------------------------------------------------
// selftest helpers

async fn wait_until(
    cx: &mut AsyncApp,
    timeout: Duration,
    mut f: impl FnMut(&mut App) -> bool,
) -> Option<Duration> {
    let t0 = Instant::now();
    loop {
        if cx.update(|cx| f(cx)) {
            return Some(t0.elapsed());
        }
        if t0.elapsed() > timeout {
            return None;
        }
        cx.background_executor()
            .timer(Duration::from_millis(2))
            .await;
    }
}

async fn sleep(cx: &mut AsyncApp, millis: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(millis))
        .await;
}

fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) -> u32 {
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    }
}

fn send_combo(combo: Combo) -> u32 {
    let keys: &[u16] = match combo {
        Combo::CtrlAltSpace => &[VK_CONTROL, VK_MENU, VK_SPACE],
        Combo::CtrlAltShiftF12 => &[VK_CONTROL, VK_MENU, VK_SHIFT, VK_F12],
    };
    let mut v: Vec<INPUT> = keys.iter().map(|&k| key(k, 0, 0)).collect();
    v.extend(keys.iter().rev().map(|&k| key(k, 0, KEYEVENTF_KEYUP)));
    send_inputs(&v)
}

fn send_text(text: &str) -> u32 {
    let mut v = Vec::new();
    for u in text.encode_utf16() {
        v.push(key(0, u, KEYEVENTF_UNICODE));
        v.push(key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    send_inputs(&v)
}

/// Copies the window's on-screen rectangle (what DWM actually shows) and
/// counts distinct colours. ~1 means blank; many means content was painted.
fn screen_colors(hwnd: isize) -> usize {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd as HWND, &mut r) == 0 {
            return 0;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return 0;
        }
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        let mut buf = vec![0u32; (w * h) as usize];
        GetDIBits(
            mem,
            bmp,
            0,
            h as u32,
            buf.as_mut_ptr() as *mut _,
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        buf.iter().collect::<HashSet<_>>().len()
    }
}

// ---------------------------------------------------------------------------
// selftest

async fn selftest(cx: &mut AsyncApp, sh: Rc<Shared>, tx: Sender<ShellEvent>) {
    let mut fails: Vec<String> = Vec::new();
    macro_rules! check {
        ($cond:expr, $($t:tt)*) => {{
            let ok = $cond;
            let msg = format!($($t)*);
            log!("{} {}", if ok { "PASS" } else { "FAIL" }, msg);
            if !ok { fails.push(msg); }
        }};
    }

    log!("=== S0 shell thread startup");
    let ready = wait_until(cx, Duration::from_secs(5), |_| sh.shell_ready.get()).await;
    check!(ready.is_some(), "shell thread ready");
    sleep(cx, 700).await;
    let main = sh.main_hwnd.get();
    check!(visible(main), "main window visible at startup");
    log!(
        "main window on-screen distinct colours: {}",
        screen_colors(main)
    );

    log!("=== S1 close-to-tray (hide) x5");
    sh.close_mode.set(CloseMode::HideToTray);
    for i in 1..=5 {
        let hwnd = sh.main_hwnd.get();
        let calls0 = sh.should_close_calls.get();
        unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
        let hidden = wait_until(cx, Duration::from_secs(2), |_| !visible(hwnd)).await;
        let main_id = sh.main.borrow().as_ref().map(|h| h.window_id());
        let still_listed =
            cx.update(|cx| cx.windows().iter().any(|w| Some(w.window_id()) == main_id));
        check!(
            hidden.is_some() && still_listed && sh.should_close_calls.get() == calls0 + 1,
            "cycle {i}: WM_CLOSE -> should_close called, window hidden ({:?}), still in cx.windows() ({still_listed})",
            hidden.map(ms)
        );
        let renders0 = sh.main_renders.get();
        let _ = tx.try_send(ShellEvent::MenuOpen); // same path as tray "Open"
        let shown = wait_until(cx, Duration::from_secs(2), |_| visible(hwnd)).await;
        let rerendered = wait_until(cx, Duration::from_secs(1), |_| {
            sh.main_renders.get() > renders0
        })
        .await;
        sleep(cx, 250).await;
        let colors = screen_colors(hwnd);
        check!(
            shown.is_some() && rerendered.is_some(),
            "cycle {i}: Open -> visible ({:?} ms), re-rendered ({:?} ms), foreground={}, on-screen colours={colors}",
            shown.map(ms),
            rerendered.map(ms),
            foreground(hwnd)
        );
    }

    log!("=== S2 fallback: real close, app alive with zero main windows, reopen x5");
    sh.close_mode.set(CloseMode::Destroy);
    // Drop the hidden pre-created capture window too, so the app truly has zero windows.
    let pre = sh.capture_pre.borrow_mut().take();
    if let Some(cw) = pre {
        cx.update(|cx| {
            let _ = cw.handle.update(cx, |_, window, _| window.remove_window());
        });
    }
    for i in 1..=5 {
        let hwnd = sh.main_hwnd.get();
        let main_id = sh.main.borrow().as_ref().map(|h| h.window_id());
        unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
        let gone = wait_until(cx, Duration::from_secs(2), |cx| {
            !cx.windows().iter().any(|w| Some(w.window_id()) == main_id)
        })
        .await;
        sleep(cx, 300).await; // app keeps running its event loop meanwhile
        let n_windows = cx.update(|cx| cx.windows().len());
        check!(
            gone.is_some() && n_windows == 0,
            "cycle {i}: main window destroyed ({:?} ms); app still running 300 ms later with cx.windows().len()={n_windows}",
            gone.map(ms)
        );
        let _ = tx.try_send(ShellEvent::MenuOpen);
        let reopened = wait_until(cx, Duration::from_secs(3), |_| {
            sh.main_hwnd.get() != hwnd && visible(sh.main_hwnd.get())
        })
        .await;
        check!(
            reopened.is_some(),
            "cycle {i}: Open -> new main window visible ({:?} ms)",
            reopened.map(ms)
        );
        sleep(cx, 200).await;
    }
    sh.close_mode.set(CloseMode::HideToTray);
    cx.update(|cx| {
        let pre = create_capture(cx, &sh, false, "pre-created");
        *sh.capture_pre.borrow_mut() = Some(pre);
    });

    log!("=== S3 quick capture latency (real hotkey via SendInput)");
    let combo = sh.hotkey_combo.get();
    match combo {
        Some(c) => log!("synthesizing registered combo {c:?} with SendInput"),
        None => log!("no hotkey registered; will inject hotkey events instead"),
    }
    let mut real_hotkey_hits = 0;
    for mode in [CaptureMode::PreCreated, CaptureMode::OnDemand] {
        sh.capture_mode.set(mode);
        let mut samples = Vec::new();
        for i in 1..=5 {
            let n0 = sh.hotkey_count.get();
            sh.last_latency.set(None);
            let mut t0 = Instant::now();
            sh.sendinput_at.set(Some(t0));
            if let Some(c) = combo {
                if send_combo(c) == 0 {
                    log!("SendInput returned 0");
                }
            }
            let got = wait_until(cx, Duration::from_millis(1000), |_| {
                sh.hotkey_count.get() > n0
            })
            .await;
            match got {
                Some(d) if combo.is_some() => {
                    real_hotkey_hits += 1;
                    log!(
                        "{mode:?} #{i}: real hotkey reached GPUI task {:.1} ms after SendInput",
                        ms(d)
                    );
                }
                _ => {
                    log!("{mode:?} #{i}: hotkey NOT received via SendInput; injecting event");
                    t0 = Instant::now();
                    sh.sendinput_at.set(Some(t0));
                    let _ = tx.try_send(ShellEvent::Hotkey { at: t0 });
                }
            }
            let rendered = wait_until(cx, Duration::from_secs(2), |_| {
                sh.last_latency.get().is_some()
            })
            .await;
            let hwnd = match mode {
                CaptureMode::PreCreated => sh.capture_pre.borrow().as_ref().map(|c| c.hwnd),
                CaptureMode::OnDemand => sh.capture_od.borrow().as_ref().map(|c| c.hwnd),
            }
            .unwrap_or(0);
            let vis = wait_until(cx, Duration::from_secs(1), |_| visible(hwnd)).await;
            let t_vis = t0.elapsed();
            let fg = wait_until(cx, Duration::from_millis(500), |_| foreground(hwnd)).await;
            let t_fg = t0.elapsed();
            if let Some((from_hk, from_t0)) = sh.last_latency.get() {
                samples.push((from_hk, from_t0, t_vis, fg.map(|_| t_fg)));
            }
            check!(
                rendered.is_some() && vis.is_some(),
                "{mode:?} #{i}: rendered, visible {:.1} ms after t0, foreground: {}",
                ms(t_vis),
                fg.map(|_| format!("yes, {:.1} ms after t0", ms(t_fg)))
                    .unwrap_or("NO".into())
            );
            if i == 1 && fg.is_some() {
                // Only type when our window is foreground, so keys can't land in another app.
                send_text("hi");
                sleep(cx, 300).await;
                let value = cx.update(|cx| {
                    let cw = match mode {
                        CaptureMode::PreCreated => sh.capture_pre.borrow().clone(),
                        CaptureMode::OnDemand => sh.capture_od.borrow().clone(),
                    };
                    cw.map(|cw| cw.view.read(cx).input.read(cx).value().to_string())
                });
                check!(
                    value.as_deref().is_some_and(|v| v.starts_with("hi")),
                    // Log only a prefix + length: if a human is using the machine, their own
                    // keystrokes (or a paste) can land in the popup that just took focus.
                    "{mode:?}: typed text reached the focused capture Input: starts {:?}, len {}",
                    value
                        .as_deref()
                        .map(|v| v.chars().take(2).collect::<String>()),
                    value.as_deref().map_or(0, |v| v.chars().count())
                );
            }
            sleep(cx, 100).await;
            cx.update(|cx| hide_capture(cx, &sh));
            sleep(cx, 250).await;
        }
        for (k, (hk, from_t0, vis, fg)) in samples.iter().enumerate() {
            log!(
                "LATENCY {mode:?} #{}: hotkey-event->render {:.1} ms | t0->render {} | t0->visible {:.1} ms | t0->foreground {}",
                k + 1,
                ms(*hk),
                from_t0
                    .map(|d| format!("{:.1} ms", ms(d)))
                    .unwrap_or("n/a".into()),
                ms(*vis),
                fg.map(|d| format!("{:.1} ms", ms(d)))
                    .unwrap_or("never".into())
            );
        }
    }
    log!("(t0 = just before SendInput; or the injection time if the real hotkey did not arrive)");
    check!(
        real_hotkey_hits == 10,
        "real hotkey ({combo:?} via SendInput) received {real_hotkey_hits}/10"
    );

    log!("=== S4 tokio bridge");
    let (otx, orx) = tokio::sync::oneshot::channel();
    let t0 = Instant::now();
    sh.tokio.spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let _ = otx.send((42u32, std::thread::current().name().map(str::to_owned)));
    });
    let ticks = Rc::new(Cell::new(0u32));
    let ticker = {
        let ticks = ticks.clone();
        cx.spawn(async move |cx: &mut AsyncApp| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            ticks.set(ticks.get() + 1);
        })
    };
    let got = orx.await;
    drop(ticker);
    check!(
        matches!(got, Ok((42, _))) && ticks.get() >= 8,
        "tokio oneshot awaited in GPUI task: {got:?} after {:.0} ms; GPUI 100 ms ticker fired {} times meanwhile",
        ms(t0.elapsed()),
        ticks.get()
    );

    log!("=== S5 clipboard");
    let back = cx.update(|cx| {
        let original = cx.read_from_clipboard();
        cx.write_to_clipboard(ClipboardItem::new_string("daymark-spike-clipboard".into()));
        let back = cx.read_from_clipboard().and_then(|c| c.text());
        if let Some(o) = original {
            cx.write_to_clipboard(o); // restore the user's clipboard
        }
        back
    });
    check!(
        back.as_deref() == Some("daymark-spike-clipboard"),
        "cx.write_to_clipboard / read_from_clipboard round-trip: {back:?}"
    );
    log!("open URL: cx.open_url(&str) exists (compile-checked); not invoked in selftest");

    log!("=== SUMMARY: {} failure(s)", fails.len());
    for f in &fails {
        log!("  FAIL: {f}");
    }
    log!("=== S6 Quit via the tray-Quit path (inject MenuQuit)");
    let _ = tx.try_send(ShellEvent::MenuQuit);
}

// ---------------------------------------------------------------------------

fn main() {
    START.get_or_init(Instant::now);
    let selftest_mode = std::env::args().any(|a| a == "--selftest");
    log!("start (selftest={selftest_mode})");

    let (tx, rx) = async_channel::unbounded();
    let rt = start_tokio();
    spawn_shell(tx.clone());

    if selftest_mode {
        std::thread::Builder::new()
            .name("watchdog".into())
            .spawn(|| {
                std::thread::sleep(Duration::from_secs(90));
                log!("WATCHDOG: selftest did not finish in 90 s; exiting 2");
                std::process::exit(2);
            })
            .unwrap();
    }

    // QuitMode::Explicit: on Windows the default quits when the last window closes.
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_component::init(cx);
            let sh = Rc::new(Shared {
                tokio: rt,
                close_mode: Cell::new(CloseMode::HideToTray),
                capture_mode: Cell::new(CaptureMode::PreCreated),
                main: RefCell::new(None),
                main_hwnd: Cell::new(0),
                main_renders: Cell::new(0),
                should_close_calls: Cell::new(0),
                capture_pre: RefCell::new(None),
                capture_od: RefCell::new(None),
                last_latency: Cell::new(None),
                sendinput_at: Cell::new(None),
                hotkey_count: Cell::new(0),
                shell_thread: Cell::new(0),
                shell_ready: Cell::new(false),
                hotkey_combo: Cell::new(None),
            });
            open_main(cx, &sh);
            let t0 = Instant::now();
            let pre = create_capture(cx, &sh, false, "pre-created");
            log!(
                "pre-created hidden capture window in {:.1} ms",
                ms(t0.elapsed())
            );
            *sh.capture_pre.borrow_mut() = Some(pre);
            run_event_loop(cx, rx, sh.clone());
            if selftest_mode {
                let sh = sh.clone();
                cx.spawn(async move |cx: &mut AsyncApp| selftest(cx, sh, tx).await)
                    .detach();
            }
        });
    log!("Application::run returned; exiting process");
}

#[cfg(test)]
mod tests;
