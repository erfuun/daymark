#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Daymark Desktop: startup wiring, the main window and close-to-tray.

// Autostart is registered only in release builds.
#[cfg_attr(debug_assertions, allow(dead_code))]
mod autostart;
// Wrap-up and briefing history are consumed by the briefing views that follow.
#[allow(dead_code)]
mod engine;
mod logging;
mod paths;
mod runtime;
mod settings_file;
mod shell;
mod single_instance;
mod ui;
mod window;

use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use daymark_core::{Settings, SystemClock};
use daymark_github::{GhError, GitHubClient, GitHubSource, SystemRunner};
use daymark_store::{Store, StoreError};
use gpui::{
    div, prelude::*, px, size, App, AsyncApp, Bounds, Entity, Global, QuitMode, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions,
};
use gpui_component::{button::Button, v_flex, Root};

use crate::engine::Engine;
use crate::paths::AppPaths;
use crate::runtime::{wait_or_wake, Rt};
use crate::settings_file::{load_settings, LoadedSettings};
use crate::shell::{spawn_shell, ShellEvent, ShellHandle};
use crate::ui::{CaptureWindow, MainWindow, Problems, SystemHooks, TaskAdded, UiDeps, UiFuture};
use crate::window::{hide_window, show_window};

const APP_TITLE: &str = "Daymark Desktop";
/// How often the engine checks for a new app day.
const TICK_EVERY: Duration = Duration::from_secs(60);
/// Longest wait for `gh auth token` at startup before running without GitHub.
const GH_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(20);

/// App-wide state, held as a GPUI global.
struct AppState {
    engine: Arc<Engine>,
    rt: Rt,
    /// The settings in effect, shared with the engine.
    settings: Arc<RwLock<Settings>>,
    paths: AppPaths,
    /// Startup problems (settings file, hotkey, GitHub, logging), shown in the main window.
    problems: Entity<Problems>,
    /// `None` once shut down for quitting.
    shell: Option<ShellHandle>,
    main_window: Option<WindowHandle<Root>>,
    /// The main window's root view, once the window exists.
    main_view: Option<Entity<MainWindow>>,
    /// The quick capture box, created hidden at startup.
    capture: Option<CaptureWindow>,
    /// Wakes the board poll loop early (after a settings save).
    wake_board: Arc<tokio::sync::Notify>,
}

impl Global for AppState {}

fn main() {
    // Bound for the life of the process: dropping it releases the single-instance mutex.
    let Some(instance) = single_instance::acquire_single_instance() else {
        // No logging yet: the running instance owns today's log file.
        let _ = single_instance::signal_running_instance();
        return;
    };

    let paths = match AppPaths::from_env() {
        Ok(p) => p,
        Err(e) => return fatal(format!("Could not find the app folders: {e}")),
    };
    if let Err(e) = paths.create_dirs() {
        return fatal(format!("Could not create the app folders: {e}"));
    }
    // Kept until exit so buffered log lines are flushed.
    let (_log_guard, log_error) = match logging::init(&paths.logs) {
        Ok(guard) => (Some(guard), None),
        Err(e) => (None, Some(e)),
    };
    tracing::info!("Daymark Desktop {} starting", env!("CARGO_PKG_VERSION"));

    let LoadedSettings {
        settings,
        error: settings_error,
    } = load_settings(&paths.settings);

    let store = match Store::open(&paths.db) {
        Ok(store) => store,
        Err(e) => {
            return fatal(format!(
                "Could not open the database at {}: {e}",
                paths.db.display()
            ))
        }
    };

    let rt = match Rt::start() {
        Ok(rt) => rt,
        Err(e) => return fatal(e),
    };
    let hotkey = settings.hotkey.clone();
    // Started by the Run entry at login: stay in the tray until the user opens the window.
    let start_hidden = autostart::launched_at_login(std::env::args());
    #[cfg_attr(debug_assertions, allow(unused_variables))]
    let autostart = settings.autostart;
    let settings = Arc::new(RwLock::new(settings));
    // GitHub is connected once token discovery finishes on the runtime (see `start_engine`).
    let engine = Arc::new(Engine::new(
        store,
        None,
        Arc::new(SystemClock),
        settings.clone(),
    ));

    let (tx, rx) = async_channel::unbounded();
    let show_tx = tx.clone();
    if let Err(e) = instance.watch_show_requests(move || {
        let _ = show_tx.try_send(ShellEvent::TrayOpen);
    }) {
        tracing::warn!("{e}");
    }
    let shell = match spawn_shell(&hotkey, tx) {
        Ok(shell) => shell,
        Err(e) => return fatal(format!("Could not create the tray icon: {e}")),
    };
    let hotkey_error = shell.startup_hotkey_error().map(str::to_string);

    #[cfg(not(debug_assertions))]
    if let Err(e) = autostart::set_autostart(autostart) {
        tracing::warn!("{e}");
    }

    let problems = Problems {
        settings: settings_error.map(|e| e.to_string()),
        hotkey: hotkey_error,
        github: None,
        logging: log_error,
    };

    gpui_platform::application()
        // The Windows default quits when the last window closes; the app lives in the tray.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_component::init(cx);
            let problems = cx.new(|_| problems);
            cx.set_global(AppState {
                engine,
                rt,
                settings,
                paths,
                problems,
                shell: Some(shell),
                main_window: None,
                main_view: None,
                capture: None,
                wake_board: Arc::new(tokio::sync::Notify::new()),
            });
            if start_hidden {
                tracing::info!("started at login; staying in the tray");
            } else {
                show_main(cx);
            }
            // Pre-created so it appears within the 150 ms budget (FINDINGS §5). After the main
            // window, so that window is not held back by it.
            open_capture(cx);
            listen_to_shell(cx, rx);
            start_engine(cx);
        });
    tracing::info!("Daymark Desktop stopped");
    drop(instance);
}

/// Routes tray and hotkey events.
fn listen_to_shell(cx: &mut App, rx: async_channel::Receiver<ShellEvent>) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Ok(event) = rx.recv().await {
            tracing::info!("shell event: {event:?}");
            cx.update(|cx| match event {
                ShellEvent::TrayOpen => show_main(cx),
                ShellEvent::HotkeyCapture | ShellEvent::TrayQuickAdd => show_capture(cx),
                ShellEvent::TrayQuit => quit(cx),
            });
        }
    })
    .detach();
}

fn quit(cx: &mut App) {
    // Remove the tray icon before the process goes, or it lingers until hovered.
    if let Some(shell) = cx.global_mut::<AppState>().shell.take() {
        shell.shutdown();
    }
    cx.quit();
}

/// Connects GitHub off the UI thread, then runs the day tick and the board poller.
fn start_engine(cx: &mut App) {
    let (engine, rt, settings, wake_board) = {
        let state = cx.global::<AppState>();
        (
            state.engine.clone(),
            state.rt.clone(),
            state.settings.clone(),
            state.wake_board.clone(),
        )
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        // `GitHubClient::new` runs `gh` synchronously: keep it on the blocking pool, and give
        // up waiting after a while so a hung `gh` cannot hold back the day tick.
        // The engine's locks are only taken on the runtime, never on this (UI) thread.
        let connect_engine = engine.clone();
        let connected = rt
            .run(async move {
                let discover =
                    tokio::task::spawn_blocking(|| GitHubClient::new(Arc::new(SystemRunner), None));
                let client = match tokio::time::timeout(GH_DISCOVERY_TIMEOUT, discover).await {
                    Ok(Ok(result)) => result,
                    Ok(Err(e)) => Err(GhError::Network(format!("token discovery failed: {e}"))),
                    Err(_) => Err(GhError::Network(format!(
                        "gh did not answer within {} s",
                        GH_DISCOVERY_TIMEOUT.as_secs()
                    ))),
                }?;
                connect_engine.set_github(Some(Arc::new(client) as Arc<dyn GitHubSource>));
                Ok(())
            })
            .await
            .unwrap_or_else(|e| Err(GhError::Network(e.to_string())));
        match connected {
            Ok(()) => tracing::info!("GitHub connected"),
            Err(e) => {
                tracing::warn!("GitHub not connected: {e}");
                cx.update(|cx| {
                    let problems = cx.global::<AppState>().problems.clone();
                    problems.update(cx, |p, cx| {
                        p.github = Some(e.to_string());
                        cx.notify();
                    });
                });
            }
        }

        // Ticks start after discovery, so a briefing built at startup can include merged PRs.
        let (tick_engine, tick_rt) = (engine.clone(), rt.clone());
        cx.spawn(async move |cx: &mut AsyncApp| loop {
            let e = tick_engine.clone();
            match tick_rt.run(async move { e.tick().await }).await {
                Ok(Ok(Some(_))) => tracing::info!("new briefing ready"),
                Ok(Ok(None)) => {}
                Ok(Err(e)) => tracing::warn!("day tick failed: {e}"),
                Err(e) => tracing::error!("day tick: {e}"),
            }
            // Rollover may have moved tasks onto today: the lists re-read after every tick.
            cx.update(|cx| {
                if let Some(view) = cx.global::<AppState>().main_view.clone() {
                    view.update(cx, |v, cx| v.reload_tasks(cx));
                }
            });
            cx.background_executor().timer(TICK_EVERY).await;
        })
        .detach();

        loop {
            let e = engine.clone();
            let refreshed = rt
                .run(async move {
                    let snapshot = e.refresh_board().await?;
                    Ok::<_, StoreError>((e.next_refresh_in(&snapshot), e.backoff_left(&snapshot)))
                })
                .await;
            let mut hold_until = None;
            let wait = match refreshed {
                Ok(Ok((wait, hold))) => {
                    hold_until = Some(Instant::now() + hold);
                    Some(wait)
                }
                Ok(Err(e)) => {
                    tracing::warn!("board refresh failed: {e}");
                    None
                }
                Err(e) => {
                    tracing::error!("board refresh: {e}");
                    None
                }
            };
            // After a failure, wait one poll interval and try again.
            let wait = wait.unwrap_or_else(|| {
                let settings = settings.read().unwrap_or_else(|e| e.into_inner());
                Duration::from_secs(settings.poll_interval_secs)
            });
            tracing::info!("next board refresh in {} s", wait.as_secs());
            // A settings save wakes this early, so a new poll interval or watched repo takes
            // effect now; a GitHub rate limit still holds the next call back.
            let woken = rt
                .run(wait_or_wake(wait, wake_board.clone()))
                .await
                .unwrap_or(false);
            let hold = hold_until.map_or(Duration::ZERO, |t| {
                t.saturating_duration_since(Instant::now())
            });
            if woken && !hold.is_zero() {
                tracing::info!(
                    "settings changed; GitHub asked to wait {} s",
                    hold.as_secs()
                );
                cx.background_executor().timer(hold).await;
            }
        }
    })
    .detach();
}

// ---------------------------------------------------------------------------------------------
// Quick capture.

/// Creates the capture box hidden. A task added from it reloads the main window's lists, even
/// while that window is hidden (after a login start it may not exist yet; it then loads fresh).
fn open_capture(cx: &mut App) -> Option<CaptureWindow> {
    let deps = ui_deps(cx);
    match CaptureWindow::open_hidden(deps, cx) {
        Ok(capture) => {
            cx.subscribe(&capture.view(), |_, _: &TaskAdded, cx| {
                if let Some(view) = cx.global::<AppState>().main_view.clone() {
                    view.update(cx, |v, cx| v.reload_tasks(cx));
                }
            })
            .detach();
            cx.global_mut::<AppState>().capture = Some(capture.clone());
            Some(capture)
        }
        Err(e) => {
            tracing::error!("could not create the capture window: {e}");
            None
        }
    }
}

/// Shows the capture box, creating it again if it was never created or is gone.
fn show_capture(cx: &mut App) {
    if let Some(capture) = cx.global::<AppState>().capture.clone() {
        match capture.show(cx) {
            Ok(()) => return,
            Err(e) => tracing::warn!("capture window gone ({e}); creating it again"),
        }
    }
    if let Some(capture) = open_capture(cx) {
        if let Err(e) = capture.show(cx) {
            tracing::error!("could not show the capture window: {e}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Main window and close-to-tray. GPUI cannot hide a window on Windows, so hide and show go
// through Win32 `ShowWindow` on the window's HWND (`window.rs`, FINDINGS §4).

/// Shows the main window, opening it if it does not exist.
fn show_main(cx: &mut App) {
    if let Some(handle) = cx.global::<AppState>().main_window {
        let shown = handle.update(cx, |_, window, _| show_window(window));
        if shown.is_ok() {
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(960.), px(680.)), cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(APP_TITLE.into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let deps = ui_deps(cx);
    let mut main_view = None;
    let opened = cx.open_window(options, |window, cx| {
        // Closing hides to the tray; tray "Quit" exits.
        window.on_window_should_close(cx, |window, _| {
            hide_window(window);
            false
        });
        let view = cx.new(|cx| MainWindow::new(deps, window, cx));
        main_view = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    });
    match opened {
        Ok(handle) => {
            let state = cx.global_mut::<AppState>();
            state.main_window = Some(handle);
            state.main_view = main_view;
        }
        Err(e) => tracing::error!("could not open the main window: {e}"),
    }
}

/// What the views need, taken from the app state.
fn ui_deps(cx: &App) -> UiDeps {
    let state = cx.global::<AppState>();
    UiDeps {
        engine: state.engine.clone(),
        rt: state.rt.clone(),
        settings: state.settings.clone(),
        settings_path: state.paths.settings.clone(),
        hooks: Rc::new(AppHooks {
            rt: state.rt.clone(),
        }),
        problems: state.problems.clone(),
        wake_board: state.wake_board.clone(),
    }
}

/// The Settings view's hotkey and autostart, through the shell thread and the registry.
struct AppHooks {
    rt: Rt,
}

impl SystemHooks for AppHooks {
    fn set_hotkey(&self, hotkey: &str, cx: &mut App) -> UiFuture<Result<(), String>> {
        let Some(shell) = cx.global::<AppState>().shell.as_ref() else {
            return Box::pin(async { Err("the tray is shutting down".to_string()) });
        };
        // Queue the change now; wait for the shell thread's answer (up to 2 s) off the UI thread.
        let reply = shell.request_hotkey(hotkey);
        let wait = self.rt.run(async move {
            tokio::task::spawn_blocking(move || reply.wait())
                .await
                .unwrap_or_else(|e| Err(format!("the hotkey change failed: {e}")))
        });
        Box::pin(async move { wait.await.unwrap_or_else(|e| Err(e.to_string())) })
    }

    fn set_autostart(&self, enabled: bool, _: &mut App) -> UiFuture<Result<(), String>> {
        // Debug builds never touch the registry.
        if cfg!(debug_assertions) {
            tracing::info!("debug build: autostart left alone (wanted {enabled})");
            return Box::pin(async {
                Err("debug builds never change the Run entry; a release build will".to_string())
            });
        }
        let change = self.rt.run(async move {
            tokio::task::spawn_blocking(move || autostart::set_autostart(enabled))
                .await
                .unwrap_or_else(|e| Err(format!("the autostart change failed: {e}")))
        });
        Box::pin(async move { change.await.unwrap_or_else(|e| Err(e.to_string())) })
    }
}

// ---------------------------------------------------------------------------------------------
// Fatal startup errors.

/// Shows `message` in a small window and returns once the user closes it.
fn fatal(message: String) {
    tracing::error!("{message}");
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_component::init(cx);
            let bounds = Bounds::centered(None, size(px(520.), px(220.)), cx);
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_TITLE.into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            let message: SharedString = message.into();
            let opened = cx.open_window(options, move |window, cx| {
                window.on_window_should_close(cx, |_, cx| {
                    cx.quit();
                    true
                });
                let view = cx.new(|_| ErrorView { message });
                cx.new(|cx| Root::new(view, window, cx))
            });
            if let Err(e) = opened {
                tracing::error!("could not open the error window: {e}");
                cx.quit();
            }
        });
}

struct ErrorView {
    message: SharedString,
}

impl Render for ErrorView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_6()
            .gap_3()
            .child(div().text_lg().child("Daymark Desktop could not start"))
            .child(self.message.clone())
            .child(
                Button::new("quit")
                    .label("Quit")
                    .on_click(|_, _, cx| cx.quit()),
            )
    }
}
