# Spike findings: tray, hotkey, close-to-tray, quick capture, tokio and GPUI tests on Windows

Spike crate: `spikes/tray-hotkey`. The code is throwaway; this file is the deliverable. Tasks 11–12 read it.

Machine: Windows 11 Pro 10.0.26300, x86_64-pc-windows-msvc, rustc 1.99.1. All timings are from a **debug** build.

How it was verified:
- `cargo run -- --selftest` drives the app with Win32 calls (`SendInput`, `PostMessageW(WM_CLOSE)`, `IsWindowVisible`, `GetForegroundWindow`, a screen BitBlt), logs `PASS`/`FAIL` lines, then quits through the tray-Quit code path.
  - Final run: `SUMMARY: 0 failure(s)`, exit code 0, no process left running.
- `cargo test`: 3/3 pass, run three times in a row.

Things a script could not do are listed at the end under **NEEDS MANUAL CHECK**.

## Answers

| Question | Answer |
|---|---|
| Does the shell thread work? | **Yes.** The tray icon, its menu and the global hotkey are all created on a dedicated `std::thread` that runs its own `GetMessageW` loop. Events reach a GPUI foreground task over `async_channel`. The main-thread fallback was not needed and was not built. |
| Close-interception API | **`Window::on_window_should_close(&self, cx: &App, f: impl Fn(&mut Window, &mut App) -> bool + 'static)`**. Returning `false` cancels the close. GPUI has **no hide-window API on Windows** (see §4), so the window is hidden with Win32 `ShowWindow(hwnd, SW_HIDE)` on the HWND taken from `raw_window_handle`. **Hide-to-tray works: 5/5 cycles.** The fallback was also tested: closing for real and reopening from the tray, with `QuitMode::Explicit` and zero windows alive, works 5/5. |
| Pre-create or on-demand for quick capture? | **Pre-create it hidden.** Pre-created: at most about 16 ms from the hotkey to visible and foreground, and 8–9 ms to the first render on re-shows. On-demand: about 250–265 ms, because `open_window` alone takes about 250 ms in debug. Only pre-create fits the ~150 ms budget. |
| Does the tokio bridge work? | **Yes.** A GPUI task awaited a `tokio::sync::oneshot` filled by a 2-worker runtime on its own thread: the value 42 arrived after 1003–1010 ms. A GPUI 100 ms timer ticked 9 times during the wait, so the UI stayed responsive. |
| Does `#[gpui::test]` work on Windows? | **Yes.** It renders a gpui-component `Input`, simulates typing and awaits a future: PASS. |
| Can a GPUI test await an external tokio runtime? | **Only with `cx.executor().allow_parking()`.** Without it, the test scheduler panics with `Parking forbidden`. The repo has a test that pins this down (`#[should_panic]`). See §5b for the `Rt` recommendation. |
| Clipboard API | `cx.write_to_clipboard(ClipboardItem::new_string(String))` and `cx.read_from_clipboard() -> Option<ClipboardItem>`, then `.text() -> Option<String>`. Round-trip verified. |
| Open-URL API | `cx.open_url(&str)`. It compiles and is wired to a button, but was not invoked automatically (manual check). |
| Version conflicts between gpui-pre and gpui-component? | **None.** gpui-component 0.11.0 pins `gpui-pre =0.3.14`. **But gpui-pre on its own cannot open a window.** It ships no platform, so `gpui-pre-platform =0.3.14` must be added (see §1). |
| Default hotkey `Ctrl+Alt+Space` | **Registration FAILED on this machine:** `HotKey already registered`, because another program already owns the combo. The mechanism was proven with a fallback combo, `Ctrl+Alt+Shift+F12`: SendInput reached the app 10/10. **Tasks 11–12 must handle registration failure** (see §3). |

## 1. Crates and versions (resolved in Cargo.lock)

| Crate | Version |
|---|---|
| gpui-pre (as `gpui`) | 0.3.14 |
| gpui-pre-platform (as `gpui_platform`) | 0.3.14 |
| gpui-pre-windows (pulled in by the platform crate) | 0.3.14 |
| gpui-pre-scheduler (test scheduler) | 0.3.14 |
| gpui-component | 0.11.0 |
| gpui-base (pulled in by gpui-component) | 0.11.0 |
| tray-icon | 0.27.0 |
| muda (tray-icon's menu crate) | 0.22.0 |
| global-hotkey | 0.10.0 |
| tokio | 1.54.1 |
| async-channel | 2.5.0 |
| raw-window-handle | 0.6.2 |
| windows-sys (spike's own Win32 calls) | 0.61.2 |

Several `windows` / `windows-sys` major versions coexist in the lock: windows 0.57, 0.58, 0.61 and 0.62, and windows-sys 0.48, 0.52, 0.59 and 0.61. That is normal and caused no conflict.
- gpui-pre and gpui-pre-windows use `windows` 0.62.
- tray-icon uses `windows-sys` 0.61.
- global-hotkey uses `windows-sys` 0.59.

Working `Cargo.toml` dependencies:

```toml
[dependencies]
gpui = { package = "gpui-pre", version = "=0.3.14" }
gpui-component = "=0.11.0"
gpui_platform = { package = "gpui-pre-platform", version = "=0.3.14" }   # REQUIRED: the Windows platform
tray-icon = "0.27"
global-hotkey = "0.10"
async-channel = "2"
tokio = { version = "1", features = ["rt-multi-thread", "time", "sync"] }
raw-window-handle = "0.6"   # must match gpui-pre's (0.6) so HasWindowHandle is the same trait
windows-sys = { version = "0.61", features = ["Win32_Foundation", "Win32_Graphics_Gdi",
  "Win32_System_Threading", "Win32_UI_Input_KeyboardAndMouse", "Win32_UI_WindowsAndMessaging"] }

[dev-dependencies]
gpui = { package = "gpui-pre", version = "=0.3.14", features = ["test-support"] }
gpui-component = { version = "=0.11.0", features = ["test-support"] }
```

Why `gpui-pre-platform` is needed:
- gpui-pre 0.3.14 has only `Application::with_platform(Rc<dyn Platform>)`. It has no built-in `Application::new()` that would open the OS platform.
- `gpui_platform::application()` returns `Application::with_platform(current_platform(false))`. On Windows that is `gpui_windows::WindowsPlatform`.
- The alternative is `gpui-kit = "0.11.0"`. It bundles gpui-pre, gpui-pre-platform, gpui-base, gpui-component and assets, and re-exports them as `gpui_kit::*`, `gpui_kit::component` and `gpui_kit::platform`. Its entry points are `gpui_kit::application()`, `gpui_kit::init` and `gpui_kit::open_window`, and its test macro is `#[gpui_kit::test]`. It was inspected but **not compiled** in this spike.

Whether `gpui-component/test-support` is strictly needed was not isolated. It was enabled, and it turns on `gpui-base/test-support`.

## 2. App entry point, windows and Root

```rust
gpui_platform::application()
    .with_quit_mode(QuitMode::Explicit)   // REQUIRED: the Windows default quits when the last window closes
    .run(move |cx| {
        gpui_component::init(cx);         // before any gpui-component widget
        let handle: WindowHandle<Root> = cx.open_window(opts, |window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a task..."));
            let view  = cx.new(|_| MainView { input, .. });
            cx.new(|cx| Root::new(view, window, cx))   // gpui_component::Root (= gpui_base::Root) wraps every window
        })?;
    });
```

- Widgets used, and the paths that compiled:
  - `gpui_component::input::{Input, InputState}`. `InputState` is `gpui_base::input::InputBaseState<InputMode>`, re-exported.
  - `gpui_component::button::{Button, ButtonVariants as _}`, for `.primary()`.
  - `gpui_component::{v_flex, Root}`.
  - `Input::new(&Entity<InputState>)` and `Button::new(id).label(..).on_click(..)`.
- The window title comes from `TitlebarOptions { title: Some("Daymark Desktop".into()), ..Default::default() }`.
- `Application::run` **returns** after `cx.quit()` on Windows, and the process exits with code 0.

## 3. Shell thread (tray + hotkey)

Everything below runs on one `std::thread` named "shell":

```rust
let menu = Menu::new();                                   // tray_icon::menu (= muda 0.22)
menu.append_items(&[&open, &quick, &PredefinedMenuItem::separator(), &quit])?;
MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| { /* match e.id; tx.try_send(..) */ })));
TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| { /* Click{button: Left, button_state: Up} */ }));
GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
    if e.state == HotKeyState::Pressed { tx.try_send(ShellEvent::Hotkey { at: Instant::now() }); }  // Released also fires
}));
let tray = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false)
    .with_tooltip("Daymark").with_icon(Icon::from_rgba(rgba, 32, 32)?).build()?;   // TrayIcon is !Send: keep it on this thread
let manager = GlobalHotKeyManager::new()?;                 // create on THIS (pumping) thread
manager.register(HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space))?;
loop { GetMessageW(..) > 0 => TranslateMessage + DispatchMessageW }   // windows-sys
// after WM_QUIT: manager.unregister_all(..); drop(tray) removes the icon; tx.send_blocking(Exited)
```

- **API signatures that differ from older docs:**
  - muda 0.22: `MenuEvent::set_event_handler` takes `Option<Arc<dyn Fn(MenuEvent) + Send + Sync>>`, an `Arc` rather than a generic closure.
  - The `TrayIconEvent` and `GlobalHotKeyEvent` handlers are generic `F: Fn(..) + Send + Sync + 'static`.
- **Handlers run inside `DispatchMessageW` on the shell thread.** Forward with `try_send` on an unbounded `async_channel` and return.
- **GPUI side:** `cx.spawn(async move |cx: &mut AsyncApp| while let Ok(ev) = rx.recv().await { cx.update(|cx| ..) })`, with `AsyncApp::update` returning `R` directly.
  - `SendInput` to the hotkey event on the shell thread: **1.6–2.4 ms**. Derived per sample as (t0 → render) − (hotkey event → render).
  - Shell thread to the GPUI handler: **1.2–2.4 ms**, from the `hotkey -> GPUI task (X ms after shell thread saw it)` log lines.
  - Total, keypress to GPUI handler: **about 3–5 ms**. The selftest's own "reached GPUI task 11–14 ms" lines include 2 ms polling and the handler's own work, so they are upper bounds.
- **Quit:**
  1. The tray "Quit" event arrives on the GPUI task.
  2. `PostThreadMessageW(shell_thread_id, WM_QUIT, 0, 0)`.
  3. The loop exits and the tray icon is dropped.
  4. `Exited` is sent.
  5. GPUI calls `cx.quit()`.
  6. `Application::run` returns.

  The whole sequence takes about 4 ms. Get the thread id with `GetCurrentThreadId()` on the shell thread and send it in a `Ready` event.
- **Hotkey conflict (important):**
  - On this machine `register(Ctrl+Alt+Space)` returned `HotKey already registered: HotKey { mods: Modifiers(ALT | CONTROL), key: Space, .. }`. Another running program owns it.
  - The spike then registered `Ctrl+Alt+Shift+F12`. A real `SendInput` of that combo fired the handler **10/10**.
  - Consequence for Tasks 11–12: registration can fail at startup. The app must:
    - keep running when it does;
    - show the failure, for example in the tray tooltip or the Settings screen;
    - let the user pick another combo.
  - It may also be worth reconsidering the default.

## 4. Close to tray

- **GPUI cannot hide a window on Windows:**
  - `App::hide()` is an empty function in gpui-pre-windows (`fn hide(&self) {}`).
  - There is no `Window::hide`/`show`/`set_visible`.
  - `Window::activate_window()` does **not** re-show a window you hid with `SW_HIDE`. It only applies the stored "initial placement" of a window created with `show: false`.
- **What works:**

```rust
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
fn hwnd_of(window: &Window) -> HWND {
    // UFCS needed: Window also has an inherent `window_handle()` returning AnyWindowHandle.
    match HasWindowHandle::window_handle(window).unwrap().as_raw() {
        RawWindowHandle::Win32(h) => h.hwnd.get() as HWND, _ => unreachable!() }
}
// in the open_window build closure:
window.on_window_should_close(cx, move |window, _cx| {
    unsafe { ShowWindow(hwnd_of(window), SW_HIDE) };
    false                                   // cancel the close
});
// tray "Open":
handle.update(cx, |_, window, _| {
    unsafe { ShowWindow(hwnd_of(window), SW_SHOW) };
    window.activate_window();               // brings it to the foreground
    window.refresh();                       // forces a redraw
})
```

- **Hide path:**
  - WM_CLOSE (the user clicks X, simulated with `PostMessageW(hwnd, WM_CLOSE)`) reaches GPUI's real `should_close` path.
  - The window is invisible within 3–15 ms (an upper bound from 2 ms polling) and is still listed in `cx.windows()`.
- **Show path:**
  - The window is visible within 14–17 ms (an upper bound from polling), its view re-renders, and `GetForegroundWindow() == hwnd`.
  - A screen capture of the window rectangle had 1,490–2,763 distinct colours, so the window was not blank after re-show. That is evidence it painted; it was not checked by eye.
- Repeated 5 times: all PASS.
- **Fallback, also proven:**
  - With `QuitMode::Explicit`, returning `true` from `should_close` destroys the window.
  - The app keeps running with `cx.windows().len() == 0`, checked 300 ms later.
  - Tray "Open" opens a new main window in about 264–274 ms. That is debug-build `open_window` cost.
  - 5/5 PASS.
- **Recommendation:** use hide-to-tray, approach A. It is fast and keeps window state. Keep the HWND helper in one place.
- **Side effect worth knowing:** gpui-pre-windows `activate()` (window.rs ~L835) injects a synthetic **Alt down/up via `SendInput`**, then calls `SetForegroundWindow`, to get around the Windows foreground lock. Every `activate_window()` therefore sends a synthetic Alt tap.

## 5. Quick-capture window and latency

- Window options: `WindowKind::PopUp` (on Windows this is `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` with no caption, so it is always on top and has no taskbar button), `titlebar: None`, `focus: true`, `is_resizable: false`, and a centred `Bounds::centered(None, size(px(560.), px(72.)), cx)`.
- **Pre-created:**
  1. Create it at startup with `show: false`. Creation took about 260 ms, paid once at startup.
  2. Each hotkey press shows it. The first show uses `window.activate_window()`, which applies the initial placement. Later shows use `ShowWindow(SW_SHOW)`, then `activate_window()` and `refresh()`.
  3. Focus the input with `input.update(cx, |s, cx| s.focus(window, cx))` (`InputState::focus(&self, &mut Window, &mut Context<Self>)`).
  4. Hide it with `ShowWindow(SW_HIDE)`.
- **On-demand:** `open_window` with `show: true` on each hotkey press, and `window.remove_window()` to close it.

Measured from real `SendInput` of the hotkey (t0), 5 samples each, debug build:

| Mode | hotkey event → first render | t0 → visible | t0 → foreground |
|---|---|---|---|
| Pre-created | 4.2–7.3 ms | 15.4–17.1 ms | 15.4–17.1 ms |
| On-demand | 248–259 ms | 252–263 ms | 252–263 ms |

- These numbers measure to `render()`, `IsWindowVisible` and `GetForegroundWindow`, not to photons on screen. Nobody judged them by eye.
- The "t0 → visible/foreground" columns are **upper bounds**. They come from the selftest polling every ~2 ms after it waited for the render.
- Tighter evidence comes from the `visible now:` field that `render()` itself logs.
  - Pre-created shows #2–#5 were already visible at first render, **8–9 ms after t0**.
  - Show #1 logged `visible now: false`, because the first `activate_window()` applies the stored placement asynchronously. It became visible shortly after.
- Typing check: after a show, `SendInput` sent the Unicode characters "hi" only while the capture window was the foreground window. The text reached the capture `Input` in both modes, so **the input really has keyboard focus**.
- **Decision: pre-create the window hidden.** Release-build `open_window` was not measured. Pre-creating wins either way: it costs nothing per press and is an order of magnitude faster in debug.
- Hazard seen during the runs: when the popup takes focus while a human is typing on the same machine, their keystrokes, and once a Ctrl+V paste, go into the popup. That is expected behaviour for a focus-taking popup, but scripted self-tests should not run while someone is using the desktop.

## 5a. tokio bridge

```rust
// own thread, kept alive:
let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_time().build()?;
let handle = rt.handle().clone();   // send out; then rt.block_on(std::future::pending::<()>())
// in a GPUI task (cx.spawn / Context::spawn):
let (tx, rx) = tokio::sync::oneshot::channel();
handle.spawn(async move { tokio::time::sleep(Duration::from_secs(1)).await; let _ = tx.send(42u32); });
let v = rx.await;   // awaited directly on GPUI's foreground executor: works
```

- Result: `Ok(42)` after 1003–1010 ms, and the value was produced on thread `tokio-rt-worker`.
- A concurrent GPUI 100 ms timer (`cx.background_executor().timer(..)`) fired 9 times during the wait, so the foreground was not blocked.
- The main window's "Run 1 s tokio job" button exercises the same path from a `cx.listener` + `cx.spawn(async move |this, cx| ..)`.

## 5b. UI test harness (`#[gpui::test]`)

`src/tests.rs`, run with `cargo test`: 3 passed, on 3 runs in a row.

```rust
#[gpui::test]
async fn input_accepts_typing_and_awaits_a_future(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) = cx.add_window_view(|window, cx| Harness { input: cx.new(|cx| InputState::new(window, cx)) });
    let input = view.read_with(cx, |v, _| v.input.clone());
    cx.update(|window, cx| input.update(cx, |s, cx| s.focus(window, cx)));
    cx.simulate_input("hello");
    assert_eq!(input.read_with(cx, |s, _| s.value()), "hello");
    assert_eq!(cx.executor().spawn(async { 21 * 2 }).await, 42);
}
```

- No `Root` wrapper was needed in the test window for `Input` and `simulate_input`.
- The tests use the headless `TestPlatform`; no real window appears.
- **External tokio inside a GPUI test:**
  - With the default scheduler, awaiting a oneshot that a real tokio runtime fills panics at `gpui-pre-scheduler-0.3.14/src/test_scheduler.rs:557` with `Parking forbidden`.
  - After `cx.executor().allow_parking()` the test passes: the scheduler blocks until the waker fires.
  - Both cases are pinned by tests (`external_tokio_without_allow_parking`, which is `#[should_panic]`, and `external_tokio_with_allow_parking`).
- **Recommendation for Tasks 12–15:** make the runtime handle (`Rt`) swappable.
  - The production implementation spawns on tokio.
  - The test implementation runs futures inline, or on the GPUI executor, so tests stay deterministic and need no real time.
  - Use `allow_parking()` only as an escape hatch for the rare test that must touch real tokio. Such a test depends on wall-clock time.

## 6. Clipboard and open URL

- Write: `cx.write_to_clipboard(ClipboardItem::new_string(text: String))`.
- Read: `cx.read_from_clipboard() -> Option<ClipboardItem>`; `ClipboardItem::text(&self) -> Option<String>`.
- Round-trip verified. The self-test saves the user's clipboard and restores it afterwards.
- Open URL: `cx.open_url(url: &str)`, which calls the platform's `open_url`. It compiles and is wired to the "Open https://example.com" button. It was **not invoked**, to avoid opening a browser during the scripted run.
- Tests: `TestAppContext::opened_url()` exists for asserting on it.

## NEEDS MANUAL CHECK

Run `cargo run` in `spikes/tray-hotkey` (interactive mode) and check:

0. **Step 1 widgets.** The main window, titled "Daymark Desktop", shows the gpui-component `Input` with the placeholder "Type a task..." and the three `Button`s, all rendered correctly. The script only proved that the window was painted with non-uniform content.
1. **Tray icon visible.** An orange dot appears in the notification area, possibly in the overflow (^) flyout. Hovering it shows the tooltip "Daymark".
2. **Tray menu clicks.** Right-click the icon and check that Open, Quick add, a separator and Quit appear. The console should log `menu event ..`, then:
   - **Open** shows the main window.
   - **Quick add** shows the capture popup.
   - **Quit** logs `message loop ended`, `shell exited -> cx.quit()` and `Application::run returned`. The process exits, and **the tray icon disappears without needing a mouse-over**.

   The spike tested the GPUI handlers by injecting the same events into the channel, not by clicking.
3. **Left click on the tray icon** shows the main window. Log: `tray: left click -> show main`.
4. **Real keyboard hotkey.** Press `Ctrl+Alt+Space`. On this machine it is owned by another program, so the spike registered `Ctrl+Alt+Shift+F12` instead; the startup log line `shell ready: .. hotkey registered ..` says which one. Press it physically:
   - the popup should appear centred, on top, with a blinking caret, and accept typing;
   - pressing it again hides the popup.
   - Also find out which program owns Ctrl+Alt+Space; candidates include IME or language switchers, PowerToys, launchers and chat apps.
5. **Latency by eye.** Pre-created popup: it should feel instant (log says about 16 ms). For comparison there is no interactive on-demand toggle; the numbers are in §5.
6. **Close to tray by eye.**
   - Click the main window's X: the window disappears and also leaves the taskbar.
   - Tray, then Open: the window comes back fully painted, at the same position, with the input text kept.
   - Repeat 5 times.
7. **Open URL.** Click "Open https://example.com": the default browser opens the page.
8. **Copy.** Type in the main input and click "Copy input to clipboard", then paste elsewhere.
9. **UI responsiveness during tokio.** Click "Run 1 s tokio job", then immediately type in the input. Typing stays smooth, and the status line shows `tokio says Ok(42) after ~1000 ms`.

If any manual check fails, the likely places to look are the shell thread's handlers (items 1–4) and the `SW_SHOW`/`activate_window` sequence (items 5–6).
