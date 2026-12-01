#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Daymark Desktop: startup wiring, the main window and close-to-tray.

// Autostart is registered only in release builds.
#[cfg_attr(debug_assertions, allow(dead_code))]
mod autostart;
mod engine;
mod logging;
mod paths;
mod runtime;
mod settings_file;
mod shell;
mod single_instance;
mod ui;
mod window;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use daymark_core::{Clock, Settings, SystemClock};
use daymark_github::{GitHubClient, GitHubSource, SystemRunner};
use daymark_store::Store;
use gpui::{
    div, prelude::*, px, size, App, AsyncApp, Bounds, Entity, Global, QuitMode, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions,
};
use gpui_component::{button::Button, v_flex, Root, TitleBar};

use crate::engine::Engine;
use crate::paths::AppPaths;
use crate::runtime::{wait_or_wake, Rt};
use crate::settings_file::{load_settings, LoadedSettings};
use crate::shell::{spawn_shell, ShellEvent, ShellHandle};
use crate::ui::{
    connect_github, tray_tooltip, BoardModel, BriefingInbox, CaptureWindow, GhConnector,
    MainWindow, Problems, SystemHooks, TaskAdded, UiDeps, UiFuture,
};
use crate::window::show_window;

const APP_TITLE: &str = "Daymark Desktop";
/// How often the engine checks for a new app day.
const TICK_EVERY: Duration = Duration::from_secs(60);

/// App-wide state, held as a GPUI global.
struct AppState {
    engine: Arc<Engine>,
    rt: Rt,
    /// The engine's clock.
    clock: Arc<dyn Clock>,
    /// The board snapshot on screen (Board view, sidebar badge, tray tooltip).
    board: Entity<BoardModel>,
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
    /// A new day's briefing waiting for the main window, and whether that window is shown (not
    /// in the tray). `MainWindow` checks for minimized itself.
    inbox: Entity<BriefingInbox>,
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
    tracing::info!("data folder: {}", paths.data_dir.display());

    let loaded = load_settings(&paths.settings);
    // Decided before the settings move into shared state: a file that could not be used leaves
    // the Run value as it is (the defaults would turn Start with Windows back on).
    let autostart = autostart::startup_autostart(&loaded, cfg!(not(debug_assertions)));
    let LoadedSettings {
        settings,
        error: settings_error,
    } = loaded;

    let store = match Store::open(&paths.db) {
        Ok(store) => store,
        Err(e) => return fatal(db_open_message(&paths.db, &e, &db_backups(&paths.db))),
    };

    let rt = match Rt::start() {
        Ok(rt) => rt,
        Err(e) => return fatal(e),
    };
    let hotkey = settings.hotkey.clone();
    // Started by the Run entry at login: stay in the tray until the user opens the window.
    let start_hidden = autostart::launched_at_login(std::env::args());
    let settings = Arc::new(RwLock::new(settings));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    // GitHub is connected once token discovery finishes on the runtime (see `start_engine`).
    let engine = Arc::new(Engine::new(store, None, clock.clone(), settings.clone()));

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

    match autostart {
        Some(enabled) => {
            if let Err(e) = autostart::set_autostart(enabled) {
                tracing::warn!("{e}");
            }
        }
        None if settings_error.is_some() => {
            tracing::warn!("settings file not used: Start with Windows left as it is")
        }
        None => {}
    }

    let problems = Problems {
        settings: settings_error.map(|e| e.to_string()),
        hotkey: hotkey_error,
        github: None,
        logging: log_error,
    };

    gpui_platform::application()
        .with_assets(gpui_kit_assets::AllAssets)
        // The Windows default quits when the last window closes; the app lives in the tray.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_component::init(cx);
            let problems = cx.new(|_| problems);
            // Loads the cached board at once, so it shows before the first refresh.
            let board = {
                let (engine, rt) = (engine.clone(), rt.clone());
                cx.new(|cx| BoardModel::new(engine, rt, cx))
            };
            let inbox = cx.new(|_| BriefingInbox::default());
            cx.set_global(AppState {
                engine,
                rt,
                clock,
                board,
                settings,
                paths,
                problems,
                shell: Some(shell),
                main_window: None,
                main_view: None,
                capture: None,
                inbox,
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
            follow_board_in_tray(cx);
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

/// Keeps the tray tooltip on the board's counts: after every refresh (including cached and
/// failed ones) and whenever GitHub connects or disconnects.
fn follow_board_in_tray(cx: &mut App) {
    let (board, problems) = {
        let state = cx.global::<AppState>();
        (state.board.clone(), state.problems.clone())
    };
    let last = Rc::new(RefCell::new(String::new()));
    let update = move |cx: &mut App| {
        let state = cx.global::<AppState>();
        let connected = state.problems.read(cx).github.is_none();
        let text = tray_tooltip(connected, state.board.read(cx).snapshot());
        if *last.borrow() == text {
            return;
        }
        tracing::info!("tray tooltip: {text}");
        if let Some(shell) = &state.shell {
            shell.set_tooltip(text.clone());
        }
        *last.borrow_mut() = text;
    };
    let on_problems = update.clone();
    cx.observe(&board, move |_, cx| update(cx)).detach();
    cx.observe(&problems, move |_, cx| on_problems(cx)).detach();
}

/// How the app connects to GitHub: `gh auth token`, then the client.
fn system_connector() -> GhConnector {
    Arc::new(|| {
        GitHubClient::new(Arc::new(SystemRunner), None)
            .map(|client| Arc::new(client) as Arc<dyn GitHubSource>)
    })
}

/// Connects GitHub off the UI thread, then runs the day tick and the board poller.
fn start_engine(cx: &mut App) {
    let (engine, rt, settings, wake_board, board, inbox) = {
        let state = cx.global::<AppState>();
        (
            state.engine.clone(),
            state.rt.clone(),
            state.settings.clone(),
            state.wake_board.clone(),
            state.board.clone(),
            state.inbox.clone(),
        )
    };
    // Until discovery answers, the Board says "Connecting to GitHub…" and Refresh waits.
    board.update(cx, |m, cx| m.set_connecting(true, cx));
    cx.spawn(async move |cx: &mut AsyncApp| {
        // Rollover needs no GitHub, so it runs before discovery (which can take up to 20 s):
        // Today shows yesterday's open tasks at once and nobody adds them again. The briefing
        // waits for the first tick below, after discovery, so it can include merged PRs.
        let e = engine.clone();
        match rt.run(async move { e.roll_over().await }).await {
            Ok(Ok(outcome)) => tracing::info!("startup rollover: {outcome:?}"),
            Ok(Err(e)) => tracing::warn!("startup rollover failed: {e}"),
            Err(e) => tracing::error!("startup rollover: {e}"),
        }
        cx.update(reload_main_tasks);

        // `gh` runs on the blocking pool, with a time limit, so a hung `gh` cannot hold back
        // the day tick. The engine's locks are only taken on the runtime, never on this (UI)
        // thread.
        match connect_github(rt.clone(), system_connector()).await {
            Ok(source) => {
                let e = engine.clone();
                match rt.run(async move { e.set_github(Some(source)) }).await {
                    Ok(()) => tracing::info!("GitHub connected"),
                    Err(e) => tracing::error!("GitHub connect: {e}"),
                }
            }
            Err(e) => {
                tracing::warn!("GitHub not connected: {e}");
                cx.update(|cx| {
                    let problems = cx.global::<AppState>().problems.clone();
                    problems.update(cx, |p, cx| {
                        p.github = Some(e);
                        cx.notify();
                    });
                });
            }
        }

        cx.update(|cx| board.update(cx, |m, cx| m.set_connecting(false, cx)));

        // Ticks start after discovery, so a briefing built at startup can include merged PRs.
        let (tick_engine, tick_rt) = (engine.clone(), rt.clone());
        let mut first_tick = true;
        cx.spawn(async move |cx: &mut AsyncApp| loop {
            let e = tick_engine.clone();
            let built = match tick_rt.run(async move { e.tick().await }).await {
                // Never shown from here (no notification noise): an open window switches to it,
                // a hidden one opens on it next time it is shown (Ruling 34).
                Ok(Ok(Some(briefing))) => {
                    tracing::info!("new briefing ready for {}", briefing.day);
                    cx.update(|cx| inbox.update(cx, |i, cx| i.new_briefing(briefing, cx)));
                    true
                }
                Ok(Ok(None)) => false,
                Ok(Err(e)) => {
                    tracing::warn!("day tick failed: {e}");
                    false
                }
                Err(e) => {
                    tracing::error!("day tick: {e}");
                    false
                }
            };
            // Today's briefing may have been built by an earlier run that ended before the
            // window was opened: offer it again until it has been seen (Ruling 35).
            if std::mem::take(&mut first_tick) && !built {
                let (e, rt) = (tick_engine.clone(), tick_rt.clone());
                cx.update(|cx| inbox.update(cx, |i, cx| i.restore_unseen(e, rt, cx)));
            }
            // Rollover may have moved tasks onto today: the lists re-read after every tick.
            cx.update(reload_main_tasks);
            cx.background_executor().timer(TICK_EVERY).await;
        })
        .detach();

        // Set when a settings save ended the last wait.
        let mut settings_changed = false;
        loop {
            let e = engine.clone();
            let connected = rt
                .run(async move { e.github().is_some() })
                .await
                .unwrap_or(false);
            if !connected {
                // Paused until "Try again" on the Board connects and wakes this. A settings save
                // wakes it too; it then finds GitHub still missing and waits again, quietly.
                let wake = wake_board.clone();
                let _ = rt.run(async move { wake.notified().await }).await;
                settings_changed = false;
                continue;
            }
            // Through the shared model, so the view, the badge and the tooltip see the result.
            // A refresh already running (the Refresh button, "Try again") is shared, not
            // repeated, unless settings changed since it started: it may use the old watched
            // list, so a new one runs after it. Inside a GitHub rate limit the engine makes no
            // calls and hands back the cache, whoever asked.
            let pending = cx.update(|cx| {
                board.update(cx, |m, cx| {
                    if settings_changed {
                        m.refresh_after_current(cx)
                    } else {
                        m.refresh(cx)
                    }
                })
            });
            let refreshed = pending
                .await
                .unwrap_or_else(|_| Err("the board refresh was dropped".to_string()));
            let wait = match refreshed {
                Ok(snapshot) => {
                    let e = engine.clone();
                    match rt.run(async move { e.next_refresh_in(&snapshot) }).await {
                        Ok(wait) => Some(wait),
                        Err(e) => {
                            tracing::error!("board refresh timing: {e}");
                            None
                        }
                    }
                }
                // The model has logged it.
                Err(_) => None,
            };
            // After a failure, wait one poll interval and try again.
            let wait = wait.unwrap_or_else(|| {
                let settings = settings.read().unwrap_or_else(|e| e.into_inner());
                Duration::from_secs(settings.poll_interval_secs)
            });
            tracing::info!("next board refresh in {} s", wait.as_secs());
            // A settings save wakes this early, so a new poll interval or watched repo takes
            // effect now (within a rate limit, once it ends: the engine holds the calls back).
            settings_changed = rt
                .run(wait_or_wake(wait, wake_board.clone()))
                .await
                .unwrap_or(false);
        }
    })
    .detach();
}

/// Re-reads the main window's task lists, if the window exists.
fn reload_main_tasks(cx: &mut App) {
    if let Some(view) = cx.global::<AppState>().main_view.clone() {
        view.update(cx, |v, cx| v.reload_tasks(cx));
    }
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

fn main_window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(960.), px(680.)), cx);
    let mut options = TitleBar::window_options();
    options.titlebar = options.titlebar.map(|mut tb| {
        tb.title = Some(APP_TITLE.into());
        tb
    });
    options.window_bounds = Some(WindowBounds::Windowed(bounds));
    options.window_min_size = Some(size(px(760.), px(520.)));
    options
}

/// Shows the main window, opening it if it does not exist: tray Open, a second launch and a
/// normal startup. A briefing waiting in the inbox is the first thing it shows.
fn show_main(cx: &mut App) {
    if let Some(handle) = cx.global::<AppState>().main_window {
        let shown = handle.update(cx, |_, window, _| show_window(window));
        if shown.is_ok() {
            main_shown(cx);
            return;
        }
    }
    let options = main_window_options(cx);
    let deps = ui_deps(cx);
    let mut main_view = None;
    // Closing hides to the tray (`MainWindow::new` sets that up); tray "Quit" exits.
    let opened = cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| MainWindow::new(deps, window, cx));
        main_view = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    });
    match opened {
        Ok(handle) => {
            let state = cx.global_mut::<AppState>();
            state.main_window = Some(handle);
            state.main_view = main_view;
            main_shown(cx);
        }
        Err(e) => tracing::error!("could not open the main window: {e}"),
    }
}

/// Tells the inbox the main window is on screen; a waiting briefing opens in it.
fn main_shown(cx: &mut App) {
    let inbox = cx.global::<AppState>().inbox.clone();
    inbox.update(cx, |i, cx| i.set_main_visible(true, cx));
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
        clock: state.clock.clone(),
        board: state.board.clone(),
        connect_gh: system_connector(),
        inbox: state.inbox.clone(),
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

/// The `<db>.bak-v<N>` copies next to the database, which a migration leaves behind.
fn db_backups(db: &std::path::Path) -> Vec<std::path::PathBuf> {
    let (Some(dir), Some(name)) = (db.parent(), db.file_name()) else {
        return Vec::new();
    };
    let prefix = format!("{}.bak-v", name.to_string_lossy());
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&prefix))
        })
        .collect();
    found.sort();
    found
}

/// What the fatal window says when the database cannot be opened: what went wrong, and what
/// the user can do about it. `backups` are the `.bak-vN` copies found next to `db`.
fn db_open_message(
    db: &std::path::Path,
    e: &daymark_store::StoreError,
    backups: &[std::path::PathBuf],
) -> String {
    use daymark_store::StoreError;
    let path = db.display();
    let name = db
        .file_name()
        .map_or_else(|| "daymark.redb".into(), |n| n.to_string_lossy());
    match e {
        // The data is fine; this build is too old for it. Moving the file would look like
        // every task was lost.
        StoreError::NewerSchema { .. } => format!(
            "The database at {path} was written by a newer Daymark ({e}). Your tasks are \
             safe in it: do not move or delete it. Install the newer Daymark, then start it."
        ),
        StoreError::Locked => format!(
            "The database at {path} is open in another Daymark ({e}). Quit that one (tray \
             menu, Quit), then start Daymark again."
        ),
        StoreError::Io(_) => format!(
            "Could not open the database at {path}: {e}. Check that the file and its folder \
             can be read and written (not read-only, not held by another program), then \
             start Daymark again."
        ),
        StoreError::Corrupt(_) | StoreError::Codec(_) | StoreError::Db(_) => {
            let restore = match backups.last() {
                Some(bak) => format!(
                    " Or restore the backup instead: {} is next to it; rename it to {name} \
                     once the damaged file is out of the way.",
                    bak.display()
                ),
                None => String::new(),
            };
            format!(
                "Could not read the database at {path}: {e}. To start over, Quit Daymark, \
                 then move or rename that file (for example to {name}.damaged) so it is kept \
                 for later.{restore} Then start Daymark again: with no file there, it \
                 creates a new, empty database."
            )
        }
    }
}

/// Shows `message` in a small window and returns once the user closes it.
fn fatal(message: String) {
    tracing::error!("{message}");
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_component::init(cx);
            let bounds = Bounds::centered(None, size(px(600.), px(320.)), cx);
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use daymark_store::StoreError;
    use gpui::{px, size, TestAppContext};

    use super::{db_backups, db_open_message, main_window_options, APP_TITLE};

    const DB: &str = r"C:\Users\me\AppData\Roaming\Daymark\daymark.redb";

    #[test]
    fn corrupt_db_message_names_the_way_out() {
        for e in [
            StoreError::Corrupt("bad page".into()),
            StoreError::Codec("unexpected end".into()),
            StoreError::Db("table mismatch".into()),
        ] {
            let msg = db_open_message(Path::new(DB), &e, &[]);
            assert!(msg.contains(DB), "{msg}");
            assert!(msg.contains(&e.to_string()), "{msg}");
            assert!(msg.contains("Quit Daymark"), "{msg}");
            assert!(msg.contains("move or rename"), "{msg}");
            assert!(msg.contains("start Daymark again"), "{msg}");
        }
    }

    #[test]
    fn corrupt_db_message_offers_a_backup_when_there_is_one() {
        let bak = PathBuf::from(format!("{DB}.bak-v1"));
        let e = StoreError::Corrupt("bad page".into());
        let msg = db_open_message(Path::new(DB), &e, std::slice::from_ref(&bak));
        assert!(msg.contains(&bak.display().to_string()), "{msg}");
        assert!(msg.contains("rename it to daymark.redb"), "{msg}");
        let without = db_open_message(Path::new(DB), &e, &[]);
        assert!(!without.contains(".bak-v"), "{without}");
    }

    #[test]
    fn newer_or_locked_db_is_never_moved_aside() {
        let newer = StoreError::NewerSchema {
            found: 3,
            supported: 1,
        };
        let msg = db_open_message(Path::new(DB), &newer, &[]);
        assert!(msg.contains("newer Daymark"), "{msg}");
        assert!(!msg.contains("move or rename"), "{msg}");
        let msg = db_open_message(Path::new(DB), &StoreError::Locked, &[]);
        assert!(msg.contains("start Daymark again"), "{msg}");
        assert!(!msg.contains("move or rename"), "{msg}");
    }

    #[test]
    fn backups_are_found_next_to_the_db() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("daymark.redb");
        for name in [
            "daymark.redb",
            "daymark.redb.bak-v2",
            "daymark.redb.bak-v1",
            "other.bak-v1",
        ] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }
        assert_eq!(
            db_backups(&db),
            [
                dir.path().join("daymark.redb.bak-v1"),
                dir.path().join("daymark.redb.bak-v2")
            ]
        );
    }

    #[gpui::test]
    fn main_window_options_preserves_app_title_and_bounds(cx: &mut TestAppContext) {
        let options = cx.update(|cx| main_window_options(cx));
        let titlebar = options.titlebar.expect("titlebar options");
        assert_eq!(titlebar.title.as_deref(), Some(APP_TITLE));
        assert!(titlebar.appears_transparent);
        assert!(options.window_bounds.is_some());
        assert_eq!(options.window_min_size, Some(size(px(760.), px(520.))));
    }
}
