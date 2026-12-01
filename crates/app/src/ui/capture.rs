//! The quick capture box (spec §8.2): a small, always-on-top window with one field.
//!
//! Enter adds the text to today (or tomorrow) and closes the box, Tab switches between today
//! and tomorrow, Esc closes it without saving. Clicking elsewhere does the same as Esc, so the
//! next open always starts empty on today and a blind capture never merges into an old draft.
//!
//! The window is created hidden at startup and shown on each hotkey press or tray Quick add:
//! pre-created, it appeared about 16 ms after the keypress in the spike; created on demand it
//! took about 250 ms (`spikes/tray-hotkey/FINDINGS.md` §5). Placement, foreground and hiding
//! are Win32 calls (`crate::window`), made from a spawned task so GPUI can handle the messages
//! they send. On GPUI's test platform there is no HWND and those calls are skipped.

use std::time::Instant;

use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, Entity, EventEmitter, FontWeight, Hsla,
    Keystroke, SharedString, Subscription, Window, WindowBounds, WindowHandle, WindowKind,
    WindowOptions,
};
use gpui_component::input::{Escape, IndentInline, Input, InputEvent, InputState, OutdentInline};
use gpui_component::kbd::Kbd;
use gpui_component::{h_flex, v_flex, Icon, Root};
use gpui_kit_assets::IconName;
use jiff::ToSpan;
use windows_sys::Win32::Foundation::HWND;

use super::primitives::hairline;
use super::{apply_theme, palette, UiDeps};
use crate::window::{hide_popup, hwnd_of, previous_foreground, show_popup};

/// The box's size in logical pixels.
const WIDTH: f32 = 560.;
const HEIGHT: f32 = 104.;

/// Emitted after the box added a task, so the main window can re-read its lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskAdded;

/// The day a captured task goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Today,
    Tomorrow,
}

impl Target {
    fn label(self) -> &'static str {
        match self {
            Target::Today => "Today",
            Target::Tomorrow => "Tomorrow",
        }
    }

    fn toggled(self) -> Target {
        match self {
            Target::Today => Target::Tomorrow,
            Target::Tomorrow => Target::Today,
        }
    }
}

/// Why the box is being hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hide {
    /// Esc, Alt+F4, or the task was added: give the keyboard back.
    Done,
    /// Another window took the focus: leave the focus where it went.
    Away,
}

/// The box's one field and the day label beside it.
pub struct CaptureView {
    deps: UiDeps,
    input: Entity<InputState>,
    target: Target,
    shown: bool,
    /// The window has been active since it was last shown, so losing activation now means the
    /// user went to another window.
    active_since_show: bool,
    /// An add is on its way to the engine. Enter and Esc wait for it.
    saving: bool,
    /// The window that had the keyboard before the box opened.
    restore: Option<HWND>,
    error: Option<SharedString>,
    /// When the box was last shown, until its next render (for the log).
    shown_at: Option<Instant>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TaskAdded> for CaptureView {}

impl CaptureView {
    fn new(deps: UiDeps, window: &mut Window, cx: &mut Context<Self>) -> CaptureView {
        apply_theme(window, cx);
        let appearance = window.observe_window_appearance(apply_theme);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Add a task"));
        let enter = cx.subscribe_in(&input, window, |this, _, ev, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit(window, cx);
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !this.shown {
                return;
            }
            if window.is_window_active() {
                this.active_since_show = true;
            } else if this.active_since_show {
                this.blur(window, cx);
            }
        });
        CaptureView {
            deps,
            input,
            target: Target::Today,
            shown: false,
            active_since_show: false,
            saving: false,
            restore: None,
            error: None,
            shown_at: None,
            _subscriptions: vec![appearance, enter, activation],
        }
    }

    /// Shows the box with the keyboard in its field. If it is already open, it only takes the
    /// focus back; the text stays.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let started = Instant::now();
        let hwnd = hwnd_of(window);
        let previous = hwnd.and_then(previous_foreground);
        if !self.shown {
            self.shown = true;
            self.active_since_show = window.is_window_active();
            self.restore = previous;
        } else if previous.is_some() {
            self.restore = previous;
        }
        self.shown_at = Some(started);
        self.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
        let Some(hwnd) = hwnd else {
            return;
        };
        let anchor = self.restore;
        let handle = window.window_handle();
        // Outside this update: the Win32 calls send messages that GPUI handles by updating
        // the app, which stays borrowed until this update returns.
        cx.spawn(async move |_, cx| {
            let shown = show_popup(hwnd, WIDTH, HEIGHT, anchor);
            tracing::info!(
                "capture shown in {:.1} ms: foreground {}, focused {}, alt tap {}",
                started.elapsed().as_secs_f64() * 1000.,
                shown.foreground,
                shown.focused,
                shown.used_alt_tap,
            );
            let _ = cx.update_window(handle, |_, window, _| window.refresh());
        })
        .detach();
    }

    fn toggle_target(&mut self, cx: &mut Context<Self>) {
        self.target = self.target.toggled();
        cx.notify();
    }

    /// Esc: close without saving.
    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An add on its way lands anyway: let it finish and close the box itself.
        if self.shown && !self.saving {
            self.clear(window, cx);
            self.hide(Hide::Done, window, cx);
        }
    }

    /// Another window took the focus: like Esc, but the focus stays where the user put it.
    /// An add on its way is left to finish: success clears the box, failure shows it again.
    fn blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.saving {
            self.clear(window, cx);
        }
        self.hide(Hide::Away, window, cx);
    }

    /// Enter: add the text to the target day, then close. Blank text does nothing.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.input.read(cx).value().to_string();
        if self.saving || title.trim().is_empty() {
            return;
        }
        self.saving = true;
        self.error = None;
        let (engine, target) = (self.deps.engine.clone(), self.target);
        let submitted = title.clone();
        // The engine's today, read inside the call: the day may have moved since the box opened.
        let added = self.deps.rt.run(async move {
            let today = engine.today();
            let day = match target {
                Target::Today => today,
                Target::Tomorrow => today.checked_add(1.day()).map_err(|e| e.to_string())?,
            };
            engine
                .add_task(&title, day)
                .map(drop)
                .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = added.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        cx.emit(TaskAdded);
                        // Text typed during the round trip is a new task: keep it and stay open.
                        // Otherwise clear, even if the box was hidden meanwhile, so the added
                        // text is never added again.
                        if this.input.read(cx).value() != submitted.as_str() {
                            cx.notify();
                            return;
                        }
                        this.clear(window, cx);
                        if this.shown {
                            this.hide(Hide::Done, window, cx);
                        }
                    }
                    Err(e) => {
                        // Keep the text and the day and say why, so nothing typed is lost and
                        // nobody thinks it was saved. A box hidden meanwhile comes back.
                        tracing::warn!("quick capture could not add the task: {e}");
                        this.error = Some(format!("Not added: {e}").into());
                        if !this.shown {
                            this.show(window, cx);
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Empties the field and goes back to today.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.target = Target::Today;
        self.error = None;
        cx.notify();
    }

    fn hide(&mut self, how: Hide, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = false;
        self.shown_at = None;
        let restore = self.restore.take().filter(|_| how == Hide::Done);
        cx.notify();
        if let Some(hwnd) = hwnd_of(window) {
            // As in `show`: outside this update.
            cx.spawn(async move |_, _| hide_popup(hwnd, restore))
                .detach();
        }
    }
}

fn key_hint(key: &'static str, label: &'static str, muted: Hsla) -> impl IntoElement {
    h_flex()
        .items_center()
        .gap_1p5()
        .child(Kbd::new(Keystroke::parse(key).expect("valid keystroke")).outline())
        .child(div().text_xs().text_color(muted).child(label))
}

impl Render for CaptureView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(at) = self.shown_at.take() {
            tracing::info!(
                "capture rendered {:.1} ms after show",
                at.elapsed().as_secs_f64() * 1000.
            );
        }
        let p = palette(cx);
        let (label_fg, label_bg, label_border) = match self.target {
            Target::Tomorrow => (p.accent_fg, p.accent, p.accent),
            Target::Today => (p.muted, p.elevated, p.border),
        };
        let target_pill = div()
            .id("capture-target")
            .debug_selector(|| "capture-target".into())
            .cursor_pointer()
            .px_2p5()
            .py_1()
            .min_w(px(84.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(label_border)
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(label_fg)
            .bg(label_bg)
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_target(cx);
                this.input.update(cx, |s, cx| s.focus(window, cx));
            }))
            .child(self.target.label());

        let footer = h_flex()
            .w_full()
            .items_center()
            .gap_4()
            .px_3p5()
            .py_1p5()
            .bg(p.chrome)
            .when_some(self.error.clone(), |row, e| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.danger)
                        .truncate()
                        .child(e),
                )
            })
            .when(self.error.is_none(), |row| {
                row.child(key_hint("enter", "add", p.muted))
                    .child(key_hint("tab", "switch day", p.muted))
                    .child(key_hint("escape", "close", p.muted))
            });

        v_flex()
            .id("capture")
            .debug_selector(|| "capture-frame".into())
            .size_full()
            .border_1()
            .border_color(p.popup_border)
            .bg(p.workspace)
            .text_color(p.text)
            .rounded_lg()
            .overflow_hidden()
            // A single-line field passes on Tab, Shift+Tab and an Escape it has no use for.
            // Handled here, Tab never reaches Root's focus-next binding.
            .on_action(cx.listener(|this, _: &IndentInline, _, cx| this.toggle_target(cx)))
            .on_action(cx.listener(|this, _: &OutdentInline, _, cx| this.toggle_target(cx)))
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.discard(window, cx)))
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .px_3p5()
                    .py_2p5()
                    .gap_2p5()
                    .items_center()
                    .child(
                        Icon::new(IconName::Sunrise)
                            .size(px(15.))
                            .text_color(p.accent)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.input).appearance(false).px_0()),
                    )
                    .child(target_pill),
            )
            .child(hairline(cx))
            .child(footer)
    }
}

/// The pre-created capture window and its view.
#[derive(Clone)]
pub struct CaptureWindow {
    handle: WindowHandle<Root>,
    view: Entity<CaptureView>,
}

impl CaptureWindow {
    /// Creates the window hidden, ready for [`CaptureWindow::show`].
    ///
    /// A `PopUp` window is `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` with no caption on Windows: always
    /// on top, and neither in the taskbar nor in Alt+Tab.
    pub fn open_hidden(deps: UiDeps, cx: &mut App) -> Result<CaptureWindow, String> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(WIDTH), px(HEIGHT)),
                cx,
            ))),
            titlebar: None,
            focus: true,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };
        let mut view = None;
        let handle = cx
            .open_window(options, |window, cx| {
                let v = cx.new(|cx| CaptureView::new(deps, window, cx));
                view = Some(v.clone());
                // Alt+F4 hides the box like Esc; the window is never destroyed.
                let weak = v.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    let _ = weak.update(cx, |v, cx| v.discard(window, cx));
                    false
                });
                cx.new(|cx| Root::new(v, window, cx))
            })
            .map_err(|e| e.to_string())?;
        let view = view.ok_or("the capture view was not built")?;
        Ok(CaptureWindow { handle, view })
    }

    /// Shows the box (see [`CaptureView::show`]). Fails only if the window is gone.
    pub fn show(&self, cx: &mut App) -> Result<(), String> {
        let view = self.view.clone();
        self.handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.show(window, cx))
            })
            .map_err(|e| e.to_string())
    }

    /// The box's view, which emits [`TaskAdded`].
    pub fn view(&self) -> Entity<CaptureView> {
        self.view.clone()
    }
}

#[cfg(test)]
impl CaptureWindow {
    pub fn window(&self) -> WindowHandle<Root> {
        self.handle
    }
}

#[cfg(test)]
impl CaptureView {
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn target_label(&self) -> &'static str {
        self.target.label()
    }

    pub fn value(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn error_text(&self) -> Option<SharedString> {
        self.error.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use daymark_core::Task;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use jiff::ToSpan;

    use super::*;
    use crate::ui::test_support::{center, draw, setup, Setup};

    struct Opened {
        capture: CaptureWindow,
        /// How many `TaskAdded` events the view emitted.
        added: Rc<Cell<usize>>,
        cx: VisualTestContext,
    }

    impl Opened {
        fn show(&mut self) {
            let capture = self.capture.clone();
            self.cx
                .cx
                .update(|cx| capture.show(cx))
                .expect("window alive");
            self.cx.run_until_parked();
        }

        fn shown(&self) -> bool {
            self.capture.view().read_with(&self.cx, |v, _| v.is_shown())
        }

        fn label(&self) -> &'static str {
            self.capture
                .view()
                .read_with(&self.cx, |v, _| v.target_label())
        }

        fn value(&self) -> String {
            self.capture.view().read_with(&self.cx, |v, cx| v.value(cx))
        }

        fn type_text(&mut self, text: &str) {
            self.cx.simulate_input(text);
        }

        fn press(&mut self, keys: &str) {
            self.cx.simulate_keystrokes(keys);
            self.cx.run_until_parked();
        }
    }

    fn open_capture(cx: &mut TestAppContext, s: &Setup) -> Opened {
        open_with(cx, s.deps.clone())
    }

    fn open_with(cx: &mut TestAppContext, deps: UiDeps) -> Opened {
        let capture = cx
            .update(|cx| CaptureWindow::open_hidden(deps, cx))
            .expect("capture window");
        let added = Rc::new(Cell::new(0));
        let count = added.clone();
        cx.update(|cx| {
            cx.subscribe(&capture.view(), move |_, _: &TaskAdded, _| {
                count.set(count.get() + 1)
            })
            .detach()
        });
        let vcx = VisualTestContext::from_window(capture.window().into(), cx);
        vcx.run_until_parked();
        Opened {
            capture,
            added,
            cx: vcx,
        }
    }

    fn titles(tasks: Vec<Task>) -> Vec<String> {
        tasks.into_iter().map(|t| t.title).collect()
    }

    /// Deps whose engine has already rolled over to the last day jiff can represent, so
    /// adding to Tomorrow fails.
    fn deps_at_last_day(s: &Setup) -> (UiDeps, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = daymark_store::Store::open(&dir.path().join("last.redb")).unwrap();
        store.apply_rollover(jiff::civil::Date::MAX).unwrap();
        let engine =
            crate::engine::Engine::new(store, None, s.clock.clone(), s.deps.settings.clone());
        let mut deps = s.deps.clone();
        deps.engine = std::sync::Arc::new(engine);
        (deps, dir)
    }

    impl Opened {
        /// Runs `f` on the view in one update, without running other tasks in between.
        fn with_view(
            &mut self,
            f: impl FnOnce(&mut CaptureView, &mut Window, &mut Context<CaptureView>),
        ) {
            let view = self.capture.view();
            self.cx
                .update(|window, cx| view.update(cx, |v, cx| f(v, window, cx)));
            self.cx.run_until_parked();
        }

        fn error(&self) -> Option<SharedString> {
            self.capture
                .view()
                .read_with(&self.cx, |v, _| v.error_text())
        }

        /// The box becomes the active window once shown, as on Windows.
        fn activate(&mut self) {
            self.cx.update(|window, _| window.activate_window());
            self.cx.run_until_parked();
        }
    }

    #[gpui::test]
    async fn enter_adds_to_today_and_closes(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let mut w = open_capture(cx, &s);
        w.show();
        assert!(w.shown());
        assert_eq!(w.label(), "Today");

        w.type_text("call bank");
        w.press("enter");

        assert_eq!(titles(e.tasks_on(e.today()).unwrap()), ["call bank"]);
        assert!(!w.shown(), "the box hides after adding");
        assert_eq!(w.added.get(), 1, "the main window is told to reload");
        assert_eq!(w.value(), "", "the field is cleared");
    }

    #[gpui::test]
    async fn tab_toggles_tomorrow(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let today = e.today();
        let tomorrow = today.checked_add(1.day()).unwrap();
        let mut w = open_capture(cx, &s);
        w.show();

        w.type_text("plan");
        w.press("tab");
        assert_eq!(w.label(), "Tomorrow");
        // Tab neither inserted anything nor moved focus out of the field.
        w.type_text(" sprint");
        assert_eq!(w.value(), "plan sprint");

        w.press("enter");
        assert_eq!(titles(e.tasks_on(tomorrow).unwrap()), ["plan sprint"]);
        assert!(e.tasks_on(today).unwrap().is_empty());
        assert!(!w.shown());

        w.show();
        assert_eq!(w.label(), "Today");
        w.press("tab");
        w.press("tab");
        assert_eq!(w.label(), "Today");
        assert!(w.shown());
    }

    #[gpui::test]
    async fn esc_discards(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let today = e.today();
        let mut w = open_capture(cx, &s);
        w.show();
        assert!(w.shown());

        w.type_text("never mind");
        w.press("escape");

        assert!(e.tasks_on(today).unwrap().is_empty());
        assert!(e
            .tasks_on(today.checked_add(1.day()).unwrap())
            .unwrap()
            .is_empty());
        assert!(!w.shown(), "Esc hides the box");
        assert_eq!(w.added.get(), 0);
    }

    #[gpui::test]
    async fn empty_enter_does_nothing(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let mut w = open_capture(cx, &s);
        w.show();

        w.type_text("   ");
        w.press("enter");

        assert!(e.tasks_on(e.today()).unwrap().is_empty());
        assert!(w.shown(), "the box stays open");
        assert_eq!(w.added.get(), 0);
    }

    #[gpui::test]
    async fn reopen_starts_empty_on_today(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let mut w = open_capture(cx, &s);
        w.show();
        w.type_text("draft");
        w.press("tab");
        assert_eq!(w.label(), "Tomorrow");
        w.press("escape");
        assert!(!w.shown());

        w.show();
        assert!(w.shown());
        assert_eq!(w.value(), "");
        assert_eq!(w.label(), "Today");
        // Typing goes straight into the field again.
        w.type_text("next");
        assert_eq!(w.value(), "next");
    }

    /// Ruling 31: a draft left by a click-away never merges into the next blind capture.
    #[gpui::test]
    async fn clicking_away_discards_the_draft(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let mut w = open_capture(cx, &s);
        w.show();
        w.activate();
        w.type_text("half a thought");
        w.press("tab");

        w.cx.deactivate_window();
        assert!(!w.shown(), "losing focus hides the box");
        assert!(e.tasks_on(e.today()).unwrap().is_empty());

        w.show();
        assert_eq!(w.value(), "");
        assert_eq!(w.label(), "Today");
        w.type_text("call bank");
        w.press("enter");
        assert_eq!(titles(e.tasks_on(e.today()).unwrap()), ["call bank"]);
        assert!(!w.shown());
    }

    #[gpui::test]
    async fn double_enter_adds_once(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let mut w = open_capture(cx, &s);
        w.show();
        w.type_text("call bank");
        // Both keys arrive before the add's round trip runs.
        w.press("enter enter");
        assert_eq!(titles(e.tasks_on(e.today()).unwrap()), ["call bank"]);
        assert_eq!(w.added.get(), 1);
        assert!(!w.shown());
    }

    #[gpui::test]
    async fn shift_tab_toggles_too(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let mut w = open_capture(cx, &s);
        w.show();
        w.press("shift-tab");
        assert_eq!(w.label(), "Tomorrow");
        w.type_text("x");
        assert_eq!(w.value(), "x", "the focus stayed in the field");
        w.press("shift-tab");
        assert_eq!(w.label(), "Today");
    }

    #[gpui::test]
    async fn esc_while_saving_keeps_the_add(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let mut w = open_capture(cx, &s);
        w.show();
        w.type_text("call bank");
        w.press("enter escape");
        assert_eq!(titles(e.tasks_on(e.today()).unwrap()), ["call bank"]);
        assert_eq!(w.added.get(), 1);
        assert!(!w.shown());
        assert_eq!(w.value(), "");
    }

    #[gpui::test]
    async fn text_typed_while_saving_is_kept(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let mut w = open_capture(cx, &s);
        w.show();
        w.type_text("call bank");
        let input = w.capture.view().read_with(&w.cx, |v, _| v.input.clone());
        w.with_view(move |v, window, cx| {
            v.submit(window, cx);
            input.update(cx, |i, cx| i.set_value("book dentist", window, cx));
        });
        assert_eq!(titles(e.tasks_on(e.today()).unwrap()), ["call bank"]);
        assert_eq!(w.value(), "book dentist");
        assert!(w.shown(), "the box stays open for the new text");
    }

    #[gpui::test]
    async fn failed_add_stays_open_with_the_error(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let (deps, _dir) = deps_at_last_day(&s);
        let e = deps.engine.clone();
        let mut w = open_with(cx, deps);
        w.show();
        w.type_text("call bank");
        w.press("tab");
        w.press("enter");
        assert!(w.shown());
        assert_eq!(w.value(), "call bank");
        assert_eq!(w.label(), "Tomorrow");
        assert!(w.error().is_some_and(|e| e.starts_with("Not added")));
        assert!(e.tasks_on(e.today()).unwrap().is_empty());
        assert_eq!(w.added.get(), 0);
    }

    #[gpui::test]
    async fn failed_add_after_click_away_shows_the_box_again(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let (deps, _dir) = deps_at_last_day(&s);
        let mut w = open_with(cx, deps);
        w.show();
        w.activate();
        w.type_text("call bank");
        w.press("tab");
        // Enter, then a click elsewhere before the add comes back.
        w.with_view(|v, window, cx| {
            v.submit(window, cx);
            v.blur(window, cx);
        });
        assert!(w.shown(), "the failure is not left in a hidden box");
        assert_eq!(w.value(), "call bank");
        assert_eq!(w.label(), "Tomorrow");
        assert!(w.error().is_some());
        assert_eq!(w.added.get(), 0);
    }

    #[gpui::test]
    async fn capture_renders_command_frame_and_toggles_target_without_breaking_esc(
        cx: &mut TestAppContext,
    ) {
        let s = setup(cx, None);
        let mut w = open_capture(cx, &s);
        w.show();
        draw(&mut w.cx);

        assert!(w.cx.debug_bounds("capture-frame").is_some());
        assert!(w.cx.debug_bounds("capture-target").is_some());

        w.type_text("draft task");
        w.cx.dispatch_action(IndentInline);
        w.cx.run_until_parked();
        assert_eq!(w.label(), "Tomorrow");

        w.cx.dispatch_action(Escape);
        w.cx.run_until_parked();
        assert!(!w.shown());
        assert_eq!(w.value(), "");
        assert_eq!(w.label(), "Today");
    }

    #[gpui::test]
    async fn clicking_target_pill_toggles_day_and_keeps_focus(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        let tomorrow = e.today().checked_add(1.day()).unwrap();
        let mut w = open_capture(cx, &s);
        w.show();
        draw(&mut w.cx);

        assert!(w.cx.debug_bounds("kbd:enter").is_some());
        assert!(w.cx.debug_bounds("kbd:tab").is_some());
        assert!(w.cx.debug_bounds("kbd:escape").is_some());

        let target_center = center(&mut w.cx, "capture-target");
        w.cx.simulate_click(target_center, Modifiers::none());
        w.cx.run_until_parked();
        assert_eq!(w.label(), "Tomorrow");

        w.type_text("clicked tomorrow");
        w.press("enter");
        assert_eq!(titles(e.tasks_on(tomorrow).unwrap()), ["clicked tomorrow"]);
        assert!(!w.shown());
    }
}
