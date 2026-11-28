//! Shared harness for the views' `#[gpui::test]`s: an engine (without GitHub, or over a
//! `FakeGitHub`) on a temp store and a `FakeClock`, an inline runtime, fake hotkey and autostart
//! hooks, a fake `gh` runner, and a test window wrapped in `Root` as in the app.

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::process::Output;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use daymark_core::FakeClock;
use daymark_github::{CommandRunner, FakeGitHub, GitHubSource};
use gpui::{prelude::*, Entity, Pixels, Point, TestAppContext, VisualTestContext, Window};
use gpui_component::Root;

use super::{BoardModel, BriefingInbox, GhConnector, Problems, SystemHooks, UiDeps, UiFuture};
use crate::engine::testutil::{harness, harness_no_github, Harness, DAY1};
use crate::runtime::Rt;

/// Records hotkey and autostart calls and answers with preset results.
#[derive(Default)]
pub struct FakeHooks {
    /// Every hotkey asked for, in order.
    pub hotkeys: RefCell<Vec<String>>,
    /// `Some(error)` makes `set_hotkey` fail with it.
    pub hotkey_result: RefCell<Option<String>>,
    /// Every autostart value asked for, in order.
    pub autostart: RefCell<Vec<bool>>,
}

impl SystemHooks for FakeHooks {
    fn set_hotkey(&self, hotkey: &str, _: &mut gpui::App) -> UiFuture<Result<(), String>> {
        self.hotkeys.borrow_mut().push(hotkey.to_string());
        let result = match self.hotkey_result.borrow().clone() {
            Some(e) => Err(e),
            None => Ok(()),
        };
        Box::pin(async move { result })
    }

    fn set_autostart(&self, enabled: bool, _: &mut gpui::App) -> UiFuture<Result<(), String>> {
        self.autostart.borrow_mut().push(enabled);
        Box::pin(async { Ok(()) })
    }
}

/// The deps the views take, and handles on the fakes behind them.
pub struct Setup {
    pub deps: UiDeps,
    pub clock: Arc<FakeClock>,
    pub hooks: Rc<FakeHooks>,
    /// The fake GitHub. The engine uses it only when built with [`setup_with_github`]; the
    /// default connector hands it out.
    pub gh: Arc<FakeGitHub>,
    /// Keeps the temp store alive for the test.
    pub _dir: tempfile::TempDir,
}

/// Builds the harness with no GitHub connected. `settings_path` defaults to a `settings.toml`
/// in the temp dir.
pub fn setup(cx: &mut TestAppContext, settings_path: Option<PathBuf>) -> Setup {
    build(cx, harness_no_github(DAY1), settings_path)
}

/// Builds the harness with the engine on a `FakeGitHub`.
pub fn setup_with_github(cx: &mut TestAppContext) -> Setup {
    build(cx, harness(DAY1), None)
}

/// Builds the views' deps over an engine harness the test made itself (for example over a
/// store file it filled first).
pub fn setup_from(cx: &mut TestAppContext, h: Harness) -> Setup {
    build(cx, h, None)
}

fn build(cx: &mut TestAppContext, h: Harness, settings_path: Option<PathBuf>) -> Setup {
    cx.update(gpui_component::init);
    let Harness {
        engine,
        clock,
        gh,
        settings,
        _dir: dir,
    } = h;
    let engine = Arc::new(engine);
    let rt = Rt::inline();
    let hooks = Rc::new(FakeHooks::default());
    let problems = cx.update(|cx| cx.new(|_| Problems::default()));
    let board = {
        let (engine, rt) = (engine.clone(), rt.clone());
        cx.update(|cx| cx.new(|cx| BoardModel::new(engine, rt, cx)))
    };
    let inbox = cx.update(|cx| cx.new(|_| BriefingInbox::default()));
    let fake = gh.clone();
    let connect_gh: GhConnector = Arc::new(move || Ok(fake.clone() as Arc<dyn GitHubSource>));
    let deps = UiDeps {
        engine,
        rt,
        settings,
        settings_path: settings_path.unwrap_or_else(|| dir.path().join("settings.toml")),
        hooks: hooks.clone(),
        problems,
        wake_board: Arc::new(tokio::sync::Notify::new()),
        clock: clock.clone(),
        board,
        connect_gh,
        inbox,
    };
    Setup {
        deps,
        clock,
        hooks,
        gh,
        _dir: dir,
    }
}

/// A `gh` stand-in that replays outcomes in order (the last one repeats): `Ok((exit code,
/// stdout))`, or `Err(kind)` for a failure to start the program.
pub struct FakeRunner {
    outcomes: Vec<Result<(i32, String), io::ErrorKind>>,
    calls: AtomicUsize,
}

impl FakeRunner {
    pub fn seq(outcomes: Vec<Result<(i32, String), io::ErrorKind>>) -> Arc<FakeRunner> {
        assert!(!outcomes.is_empty());
        Arc::new(FakeRunner {
            outcomes,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn exit_status(code: i32) -> std::process::ExitStatus {
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(code as u32)
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(code << 8)
    }
}

impl CommandRunner for FakeRunner {
    fn run(&self, _program: &str, _args: &[&str]) -> io::Result<Output> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        match &self.outcomes[n.min(self.outcomes.len() - 1)] {
            Err(kind) => Err(io::Error::from(*kind)),
            Ok((code, stdout)) => Ok(Output {
                status: exit_status(*code),
                stdout: stdout.clone().into_bytes(),
                stderr: Vec::new(),
            }),
        }
    }
}

/// Opens `build`'s view in a test window wrapped in `Root`, as the app does.
pub fn open<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut gpui::Context<V>) -> V + 'static,
) -> (Entity<V>, &mut VisualTestContext) {
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| {
        let view = cx.new(|cx| build(window, cx));
        *out.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = slot.borrow_mut().take().expect("view built");
    (view, vcx)
}

/// Lays the window out and paints it, recording `debug_selector` bounds.
pub fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// The centre of the element drawn with `selector`.
pub fn center(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} not drawn"))
        .center()
}
