//! Shared harness for the views' `#[gpui::test]`s: an engine without GitHub over a temp store
//! and a `FakeClock`, an inline runtime, fake hotkey and autostart hooks, and a test window
//! wrapped in `Root` as in the app.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use daymark_core::FakeClock;
use gpui::{prelude::*, Entity, Pixels, Point, TestAppContext, VisualTestContext, Window};
use gpui_component::Root;

use super::{Problems, SystemHooks, UiDeps, UiFuture};
use crate::engine::testutil::{harness_no_github, Harness, DAY1};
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
    /// Keeps the temp store alive for the test.
    pub _dir: tempfile::TempDir,
}

/// Builds the harness. `settings_path` defaults to a `settings.toml` in the temp dir.
pub fn setup(cx: &mut TestAppContext, settings_path: Option<PathBuf>) -> Setup {
    cx.update(gpui_component::init);
    let Harness {
        engine,
        clock,
        settings,
        _dir: dir,
        ..
    } = harness_no_github(DAY1);
    let hooks = Rc::new(FakeHooks::default());
    let problems = cx.update(|cx| cx.new(|_| Problems::default()));
    let deps = UiDeps {
        engine: Arc::new(engine),
        rt: Rt::inline(),
        settings,
        settings_path: settings_path.unwrap_or_else(|| dir.path().join("settings.toml")),
        hooks: hooks.clone(),
        problems,
        wake_board: Arc::new(tokio::sync::Notify::new()),
    };
    Setup {
        deps,
        clock,
        hooks,
        _dir: dir,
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
