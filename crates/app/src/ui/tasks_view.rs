//! Today (open tasks, the add field and Done today) and Upcoming (the next 7 days, then every
//! open task further out under "Later").
//!
//! Every change runs on the runtime as "mutate, then read a fresh snapshot" under one lock, so
//! the snapshot that comes back reflects every change made before it. Snapshots carry a sequence
//! number and an older one never replaces a newer one.

use std::collections::HashMap;
use std::sync::Arc;

use daymark_core::{Task, TaskId, TaskStatus};
use gpui::{
    div, prelude::*, px, Context, Entity, EventEmitter, FontWeight, Keystroke, SharedString,
    Subscription, Window,
};
use gpui_component::button::Button;
use gpui_component::calendar::{Date as PickedDate, Matcher};
use gpui_component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_component::kbd::Kbd;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit_assets::IconName;
use jiff::{civil::Date, ToSpan};

use super::primitives::{empty_state, section_header, view_header};
use super::task_row::{day_label, Details, DraggedTask, TaskRow};
use super::{is_web_link, palette, UiDeps};
use crate::engine::{Engine, EngineError};

/// How many days Upcoming shows.
const UPCOMING_DAYS: u8 = 7;

/// Which list the view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TasksMode {
    /// Open tasks for today, then Done today.
    Today,
    /// The next days, grouped by day.
    Upcoming,
}

/// Emitted by **Wrap up day** in Today's header. The main window shows the wrap-up.
pub struct WrapUpRequested;

/// What the view shows, read from the engine in one go.
#[derive(Debug, Clone, Default)]
struct Snapshot {
    today: Option<Date>,
    /// Today's open tasks, in position order.
    open: Vec<Task>,
    /// Today's done tasks.
    done: Vec<Task>,
    /// The next days and their open and done tasks (dropped ones are hidden).
    upcoming: Vec<(Date, Vec<Task>)>,
    /// Open tasks dated after the Upcoming window, by date.
    later: Vec<Task>,
}

impl Snapshot {
    fn load(engine: &Engine) -> Result<Snapshot, EngineError> {
        let today = engine.today();
        let tasks = engine.tasks_on(today)?;
        let of = |status| -> Vec<Task> {
            tasks
                .iter()
                .filter(|t| t.status == status)
                .cloned()
                .collect()
        };
        let upcoming = engine
            .upcoming(UPCOMING_DAYS)?
            .into_iter()
            .map(|(day, tasks)| {
                let shown = tasks
                    .into_iter()
                    .filter(|t| t.status != TaskStatus::Dropped)
                    .collect();
                (day, shown)
            })
            .collect();
        let later = engine
            .later(UPCOMING_DAYS)?
            .into_iter()
            .filter(|t| t.status == TaskStatus::Open)
            .collect();
        Ok(Snapshot {
            today: Some(today),
            open: of(TaskStatus::Open),
            done: of(TaskStatus::Done),
            upcoming,
            later,
        })
    }

    fn find(&self, id: TaskId) -> Option<&Task> {
        self.open
            .iter()
            .chain(&self.done)
            .chain(self.upcoming.iter().flat_map(|(_, tasks)| tasks))
            .chain(&self.later)
            .find(|t| t.id == id)
    }
}

/// The result of one round trip to the engine.
struct Outcome {
    seq: u64,
    /// The change's error, if it failed.
    error: Option<String>,
    snapshot: Result<Snapshot, String>,
}

struct Rename {
    id: TaskId,
    input: Entity<InputState>,
    _enter: Subscription,
}

/// An expanded row's editors, and the subscription that moves the task when a day is picked.
struct Expanded {
    details: Details,
    _picked: Subscription,
}

/// The Today and Upcoming lists.
pub struct TasksView {
    deps: UiDeps,
    mode: TasksMode,
    snapshot: Snapshot,
    /// Sequence number of the snapshot on screen.
    shown_seq: u64,
    /// Serialises engine round trips and numbers them.
    ops: Arc<tokio::sync::Mutex<u64>>,
    add_input: Entity<InputState>,
    rename: Option<Rename>,
    details: HashMap<TaskId, Expanded>,
    done_open: bool,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WrapUpRequested> for TasksView {}

impl TasksView {
    /// Creates the view and starts loading its data.
    pub fn new(deps: UiDeps, window: &mut Window, cx: &mut Context<Self>) -> TasksView {
        let add_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Add a task for today"));
        let subscription = cx.subscribe_in(&add_input, window, |this, input, ev, window, cx| {
            // Keep the text until the first snapshot has said which day today is.
            if let (InputEvent::PressEnter { .. }, Some(_)) = (ev, this.today()) {
                let title = input.read(cx).value().to_string();
                input.update(cx, |s, cx| s.set_value("", window, cx));
                this.add(title, cx);
            }
        });
        let mut view = TasksView {
            deps,
            mode: TasksMode::Today,
            snapshot: Snapshot::default(),
            shown_seq: 0,
            ops: Arc::new(tokio::sync::Mutex::new(0)),
            add_input,
            rename: None,
            details: HashMap::new(),
            done_open: true,
            error: None,
            _subscriptions: vec![subscription],
        };
        view.reload(cx);
        view
    }

    /// Switches between Today and Upcoming.
    pub fn set_mode(&mut self, mode: TasksMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            cx.notify();
        }
    }

    /// Re-reads everything from the engine (after a day tick, or a settings change).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.run_op(|_| Ok(()), cx);
    }

    /// Runs `change` on the runtime, then reads a fresh snapshot, and shows it.
    fn run_op(
        &mut self,
        change: impl FnOnce(&Engine) -> Result<(), EngineError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let engine = self.deps.engine.clone();
        let ops = self.ops.clone();
        let done = self.deps.rt.run(async move {
            let mut seq = ops.lock().await;
            *seq += 1;
            let error = change(&engine).err().map(|e| e.to_string());
            let snapshot = Snapshot::load(&engine).map_err(|e| e.to_string());
            Outcome {
                seq: *seq,
                error,
                snapshot,
            }
        });
        cx.spawn(async move |this, cx| {
            let outcome = done.await;
            let _ = this.update(cx, |this, cx| match outcome {
                Ok(outcome) => this.apply(outcome, cx),
                Err(e) => {
                    tracing::error!("task change: {e}");
                    this.error = Some(format!("Something went wrong: {e}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn apply(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        if let Some(e) = outcome.error {
            tracing::warn!("task change failed: {e}");
            self.error = Some(e.into());
        }
        if outcome.seq < self.shown_seq {
            return;
        }
        match outcome.snapshot {
            Ok(snapshot) => {
                self.shown_seq = outcome.seq;
                self.snapshot = snapshot;
                // Drop editors for tasks that left the view.
                let snapshot = &self.snapshot;
                self.details.retain(|id, _| snapshot.find(*id).is_some());
                if self
                    .rename
                    .as_ref()
                    .is_some_and(|r| snapshot.find(r.id).is_none())
                {
                    self.rename = None;
                }
            }
            Err(e) => {
                tracing::warn!("could not read tasks: {e}");
                self.error = Some(format!("Could not read tasks: {e}").into());
            }
        }
        cx.notify();
    }

    fn today(&self) -> Option<Date> {
        self.snapshot.today
    }

    /// Adds an open task at the end of today.
    pub fn add(&mut self, title: String, cx: &mut Context<Self>) {
        if title.trim().is_empty() {
            return;
        }
        self.error = None;
        // The engine's today, not the snapshot's: the day may have moved since it was read.
        self.run_op(move |e| e.add_task(&title, e.today()).map(drop), cx);
    }

    /// Completes (`done`) or reopens a task.
    pub fn set_done(&mut self, id: TaskId, done: bool, cx: &mut Context<Self>) {
        self.run_op(
            move |e| {
                if done {
                    e.complete_task(id)
                } else {
                    e.reopen_task(id)
                }
            },
            cx,
        );
    }

    /// Moves a task to the end of tomorrow.
    pub fn move_to_tomorrow(&mut self, id: TaskId, cx: &mut Context<Self>) {
        if let Some(tomorrow) = self.today().and_then(|d| d.checked_add(1.day()).ok()) {
            self.move_to_day(id, tomorrow, cx);
        }
    }

    /// Moves a task to the end of `day`. Past days are refused: no view shows them.
    pub fn move_to_day(&mut self, id: TaskId, day: Date, cx: &mut Context<Self>) {
        if self.today().is_some_and(|today| day < today) {
            self.error = Some(format!("Not moved: {day} is in the past").into());
            cx.notify();
            return;
        }
        self.run_op(move |e| e.move_task(id, day, u32::MAX), cx);
    }

    /// Opens the row's details, where the "Move to" date picker is.
    pub fn pick_day(&mut self, id: TaskId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.details.contains_key(&id) {
            self.toggle_details(id, window, cx);
        }
    }

    /// Marks a task dropped; it leaves the lists.
    pub fn drop_task(&mut self, id: TaskId, cx: &mut Context<Self>) {
        self.run_op(move |e| e.drop_task(id), cx);
    }

    /// A row was dropped on the row at store `position` of `day`: take that place.
    ///
    /// `position` is the store position, which counts done and dropped tasks too, so the move
    /// lands next to the target row even when hidden rows sit between them.
    pub fn drop_onto(&mut self, id: TaskId, day: Date, position: u32, cx: &mut Context<Self>) {
        let unchanged = self
            .snapshot
            .find(id)
            .is_some_and(|t| t.day == day && t.position == position);
        if !unchanged {
            self.run_op(move |e| e.move_task(id, day, position), cx);
        }
    }

    /// Replaces the title with an input; Enter saves, Escape cancels.
    pub fn start_rename(&mut self, id: TaskId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.snapshot.find(id) else {
            return;
        };
        let title = task.title.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let enter = cx.subscribe_in(&input, window, |this, _, ev, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.commit_rename(cx);
            }
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.rename = Some(Rename {
            id,
            input,
            _enter: enter,
        });
        cx.notify();
    }

    /// Saves the title being edited. Notes and link are kept.
    pub fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let title = rename.input.read(cx).value().to_string();
        let unchanged = self
            .snapshot
            .find(rename.id)
            .is_some_and(|t| t.title == title.trim());
        if !unchanged {
            // Notes and link are read from the store inside the change, not from the snapshot.
            self.run_op(move |e| e.rename_task(rename.id, &title), cx);
        }
        cx.notify();
    }

    /// Leaves the title as it was.
    pub fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.rename.take().is_some() {
            cx.notify();
        }
    }

    /// Shows or hides the notes and link editors of a row.
    pub fn toggle_details(&mut self, id: TaskId, window: &mut Window, cx: &mut Context<Self>) {
        if self.details.remove(&id).is_some() {
            cx.notify();
            return;
        }
        let Some(task) = self.snapshot.find(id) else {
            return;
        };
        let (notes, link) = (
            task.notes.clone().unwrap_or_default(),
            task.link.clone().unwrap_or_default(),
        );
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder("Notes")
                .default_value(notes)
        });
        let link = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://")
                .default_value(link)
        });
        let (day, today) = (task.day, self.today().unwrap_or(task.day));
        let picker = cx.new(|cx| {
            let mut state = DatePickerState::new(window, cx)
                .disabled_matcher(Matcher::custom(move |d| *d < today));
            state.set_date(day, window, cx);
            state
        });
        let picked = cx.subscribe_in(&picker, window, move |this, _, ev, _, cx| {
            let DatePickerEvent::Change(value) = ev;
            if let PickedDate::Single(Some(day)) = value.date() {
                this.move_to_day(id, day, cx);
            }
        });
        self.details.insert(
            id,
            Expanded {
                details: Details {
                    notes,
                    link,
                    day: picker,
                },
                _picked: picked,
            },
        );
        cx.notify();
    }

    /// Saves the notes and link of an expanded row. The title is kept.
    pub fn save_details(&mut self, id: TaskId, cx: &mut Context<Self>) {
        let Some(details) = self.details.get(&id).map(|e| &e.details) else {
            return;
        };
        let non_empty = |s: SharedString| {
            let s = s.trim().to_string();
            (!s.is_empty()).then_some(s)
        };
        let notes = non_empty(details.notes.read(cx).value());
        let link = non_empty(details.link.read(cx).value());
        // The title is read from the store inside the change, not from the snapshot.
        self.run_op(move |e| e.set_details(id, notes, link), cx);
    }

    /// Opens the row's link in the browser. Only `http` and `https` links are opened.
    pub fn open_link(&mut self, id: TaskId, cx: &mut Context<Self>) {
        let typed = self
            .details
            .get(&id)
            .map(|e| e.details.link.read(cx).value().trim().to_string());
        let saved = self.snapshot.find(id).and_then(|t| t.link.clone());
        let Some(link) = typed.filter(|l| !l.is_empty()).or(saved) else {
            return;
        };
        if is_web_link(&link) {
            cx.open_url(&link);
        } else {
            self.error = Some(format!("Not opened: {link} is not an http or https link").into());
            cx.notify();
        }
    }

    fn toggle_done_section(&mut self, cx: &mut Context<Self>) {
        self.done_open = !self.done_open;
        cx.notify();
    }

    fn row(&self, task: &Task, cx: &Context<Self>) -> TaskRow {
        let today = self.today().unwrap_or(task.day);
        TaskRow::new(task.clone(), cx.entity().downgrade(), today)
            .rename(
                self.rename
                    .as_ref()
                    .filter(|r| r.id == task.id)
                    .map(|r| r.input.clone()),
            )
            .details(self.details.get(&task.id).map(|e| e.details.clone()))
    }

    fn render_today(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mono = cx.theme().mono_font_family.clone();
        let today = self
            .today()
            .map(|d| d.strftime("%A %-d %B").to_string())
            .unwrap_or_default();
        let done_count = self.snapshot.done.len();
        let wrap_up_button = div()
            .debug_selector(|| "wrap-up".into())
            .child(
                Button::new("wrap-up")
                    .label("Wrap up day")
                    .outline()
                    .small()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WrapUpRequested))),
            )
            .into_any_element();
        let add_bar = h_flex()
            .debug_selector(|| "today-add-bar".into())
            .w_full()
            .items_center()
            .gap_2()
            .px_2p5()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(p.border)
            .bg(p.control)
            .child(Icon::new(IconName::Plus).size(px(14.)).text_color(p.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.add_input).appearance(false).small()),
            )
            .child(Kbd::new(Keystroke::parse("enter").unwrap()).outline());

        v_flex()
            .gap_2()
            .child(view_header("Today", today, Some(wrap_up_button), cx))
            .child(add_bar)
            .child(
                v_flex()
                    .pt_1()
                    .gap_0p5()
                    .children(self.snapshot.open.iter().map(|t| self.row(t, cx)))
                    .when(self.snapshot.open.is_empty(), |d| {
                        d.child(
                            empty_state(
                                IconName::CircleCheck,
                                "Nothing open today",
                                Some("Add a task above or press Ctrl+Alt+Space anywhere.".into()),
                                cx,
                            )
                            .debug_selector(|| "today-empty".into()),
                        )
                    }),
            )
            .when(done_count > 0, |d| {
                let chevron = if self.done_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                };
                d.child(
                    v_flex()
                        .pt_3()
                        .gap_1()
                        .child(
                            h_flex()
                                .id("done-toggle")
                                .items_center()
                                .gap_1p5()
                                .py_1()
                                .px_1()
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.hover))
                                .child(Icon::new(chevron).size(px(14.)).text_color(p.muted))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.muted)
                                        .child("Done today"),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded_sm()
                                        .bg(p.hover)
                                        .font_family(mono.clone())
                                        .text_xs()
                                        .text_color(p.muted)
                                        .child(done_count.to_string()),
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_done_section(cx)),
                                ),
                        )
                        .when(self.done_open, |d| {
                            d.children(self.snapshot.done.iter().map(|t| self.row(t, cx)))
                        }),
                )
            })
    }

    fn render_upcoming(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mono = cx.theme().mono_font_family.clone();
        let today = self.today();
        v_flex()
            .gap_3()
            .child(view_header("Upcoming", "Next 7 days", None, cx))
            .children(self.snapshot.upcoming.iter().map(|(day, tasks)| {
                let day = *day;
                let label = today.map(|t| day_label(day, t)).unwrap_or_default();
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("day-{day}")))
                            .debug_selector(move || format!("day-{day}"))
                            .w_full()
                            .items_center()
                            .gap_2()
                            .pb_1p5()
                            .border_b_1()
                            .border_color(p.subtle_divider)
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.muted)
                            .child(label)
                            .when(!tasks.is_empty(), |this| {
                                this.child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded_sm()
                                        .bg(p.hover)
                                        .font_family(mono.clone())
                                        .text_size(px(11.))
                                        .text_color(p.muted)
                                        .child(tasks.len().to_string()),
                                )
                            })
                            // Dropping on a day header moves the task to the end of that day.
                            .drag_over::<DraggedTask>(move |s, _, _, _| {
                                s.text_color(p.accent).border_color(p.accent)
                            })
                            .on_drop(cx.listener(move |this, d: &DraggedTask, _, cx| {
                                this.move_to_day(d.id, day, cx)
                            })),
                    )
                    .children(tasks.iter().map(|t| self.row(t, cx)))
                    .when(tasks.is_empty(), |d| {
                        d.child(
                            div()
                                .py_1()
                                .px_2p5()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child("Nothing planned"),
                        )
                    })
            }))
            .when(!self.snapshot.later.is_empty(), |d| {
                d.child(
                    v_flex()
                        .gap_1()
                        .child(section_header("Later", Some(self.snapshot.later.len()), cx))
                        .children(
                            self.snapshot
                                .later
                                .iter()
                                .map(|t| self.row(t, cx).show_date(true)),
                        ),
                )
            })
    }
}

impl Render for TasksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let body = match self.mode {
            TasksMode::Today => self.render_today(cx).into_any_element(),
            TasksMode::Upcoming => self.render_upcoming(cx).into_any_element(),
        };
        div()
            .id("tasks-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .max_w(px(760.))
                    .p_6()
                    .gap_2()
                    .text_color(p.text)
                    .children(self.error.clone().map(|e| {
                        div()
                            .id("tasks-error")
                            .debug_selector(|| "tasks-error".into())
                            .text_sm()
                            .text_color(p.danger)
                            .child(e)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            }))
                    }))
                    .child(body),
            )
    }
}

// Test-only views of what is on screen.
#[cfg(test)]
impl TasksView {
    fn titles(tasks: &[Task]) -> Vec<String> {
        tasks.iter().map(|t| t.title.clone()).collect()
    }

    pub fn open_titles(&self) -> Vec<String> {
        Self::titles(&self.snapshot.open)
    }

    pub fn done_titles(&self) -> Vec<String> {
        Self::titles(&self.snapshot.done)
    }

    pub fn upcoming_titles(&self, day: Date) -> Vec<String> {
        self.snapshot
            .upcoming
            .iter()
            .find(|(d, _)| *d == day)
            .map(|(_, tasks)| Self::titles(tasks))
            .unwrap_or_default()
    }

    pub fn later_titles(&self) -> Vec<String> {
        Self::titles(&self.snapshot.later)
    }

    pub fn picker(&self, id: TaskId) -> Option<Entity<DatePickerState>> {
        self.details.get(&id).map(|e| e.details.day.clone())
    }

    pub fn renaming(&self) -> bool {
        self.rename.is_some()
    }

    pub fn error_text(&self) -> Option<SharedString> {
        self.error.clone()
    }

    pub fn open_badges(&self) -> Vec<Option<SharedString>> {
        self.snapshot
            .open
            .iter()
            .map(super::task_row::carry_badge)
            .collect()
    }

    pub fn add_input(&self) -> Entity<InputState> {
        self.add_input.clone()
    }

    pub fn shown_today(&self) -> Option<Date> {
        self.today()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use jiff::ToSpan;

    use super::*;
    use crate::ui::test_support::{center, draw, open, setup, Setup};

    fn open_tasks<'a>(
        cx: &'a mut TestAppContext,
        s: &Setup,
    ) -> (Entity<TasksView>, &'a mut VisualTestContext) {
        let deps = s.deps.clone();
        let (view, vcx) = open(cx, move |window, cx| TasksView::new(deps, window, cx));
        vcx.run_until_parked();
        (view, vcx)
    }

    fn titles(tasks: Vec<Task>) -> Vec<String> {
        tasks.into_iter().map(|t| t.title).collect()
    }

    #[gpui::test]
    async fn add_task_from_today_input(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let (view, cx) = open_tasks(cx, &s);
        let input = view.read_with(cx, |v, _| v.add_input());
        cx.update(|window, cx| input.update(cx, |i, cx| i.focus(window, cx)));
        cx.simulate_input("Review PR");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        let today = s.deps.engine.today();
        assert_eq!(
            titles(s.deps.engine.tasks_on(today).unwrap()),
            ["Review PR"]
        );
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["Review PR"]);
        assert_eq!(input.read_with(cx, |i, _| i.value()), "");
    }

    #[gpui::test]
    async fn completing_moves_row_to_done(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let task = s
            .deps
            .engine
            .add_task("Review PR", s.deps.engine.today())
            .unwrap();
        let (view, cx) = open_tasks(cx, &s);
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["Review PR"]);

        // What the row's checkbox calls.
        view.update(cx, |v, cx| v.set_done(task.id, true, cx));
        cx.run_until_parked();
        assert!(view.read_with(cx, |v, _| v.open_titles()).is_empty());
        assert_eq!(view.read_with(cx, |v, _| v.done_titles()), ["Review PR"]);

        // Un-checking reopens it.
        view.update(cx, |v, cx| v.set_done(task.id, false, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["Review PR"]);
        assert!(view.read_with(cx, |v, _| v.done_titles()).is_empty());
    }

    #[gpui::test]
    async fn move_to_tomorrow_shows_in_upcoming(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let today = s.deps.engine.today();
        let task = s.deps.engine.add_task("Review PR", today).unwrap();
        let (view, cx) = open_tasks(cx, &s);

        // What the menu's "Move to tomorrow" calls.
        view.update(cx, |v, cx| v.move_to_tomorrow(task.id, cx));
        cx.run_until_parked();
        let tomorrow = today.checked_add(1.day()).unwrap();
        assert!(view.read_with(cx, |v, _| v.open_titles()).is_empty());
        assert_eq!(
            view.read_with(cx, |v, _| v.upcoming_titles(tomorrow)),
            ["Review PR"]
        );
        view.update(cx, |v, cx| v.set_mode(TasksMode::Upcoming, cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn rollover_reflected_after_tick(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let engine = s.deps.engine.clone();
        assert!(engine.tick().await.unwrap().is_none());
        engine.add_task("Review PR", engine.today()).unwrap();
        let (view, cx) = open_tasks(cx, &s);
        assert_eq!(view.read_with(cx, |v, _| v.open_badges()), [None]);

        s.clock.advance(1.day());
        engine.tick().await.unwrap();
        // What the app's tick loop does after every tick.
        view.update(cx, |v, cx| v.reload(cx));
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |v, _| v.shown_today()),
            Some(engine.today())
        );
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["Review PR"]);
        assert_eq!(
            view.read_with(cx, |v, _| v.open_badges()),
            [Some("↻1".into())]
        );
    }

    #[gpui::test]
    async fn drop_onto_takes_the_target_place(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let today = s.deps.engine.today();
        let e = &s.deps.engine;
        let a = e.add_task("A", today).unwrap();
        let b = e.add_task("B", today).unwrap();
        let c = e.add_task("C", today).unwrap();
        // B is done: hidden from the open list but still holding store position 1.
        e.complete_task(b.id).unwrap();
        let (view, cx) = open_tasks(cx, &s);
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["A", "C"]);

        // What dropping C on A's row calls.
        view.update(cx, |v, cx| v.drop_onto(c.id, today, a.position, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["C", "A"]);
    }

    #[gpui::test]
    async fn rename_keeps_notes_and_link(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = &s.deps.engine;
        let t = e.add_task("Old", e.today()).unwrap();
        e.edit_task(t.id, "Old", Some("n".into()), Some("https://x.test".into()))
            .unwrap();
        let (view, cx) = open_tasks(cx, &s);
        cx.update(|window, cx| view.update(cx, |v, cx| v.start_rename(t.id, window, cx)));
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("New");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let stored = &e.tasks_on(e.today()).unwrap()[0];
        assert_eq!(stored.title, "New");
        assert_eq!(stored.notes.as_deref(), Some("n"));
        assert_eq!(stored.link.as_deref(), Some("https://x.test"));
    }

    #[gpui::test]
    async fn mouse_drag_and_checkbox_click(cx: &mut TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton};
        let s = setup(cx, None);
        let today = s.deps.engine.today();
        for title in ["A", "B", "C"] {
            s.deps.engine.add_task(title, today).unwrap();
        }
        let (view, cx) = open_tasks(cx, &s);
        draw(cx);

        // Drag C onto A with the mouse.
        let (from, to) = (center(cx, "row-C"), center(cx, "row-A"));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(
            point(from.x, from.y - px(8.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["C", "A", "B"]);

        // Click A's checkbox.
        draw(cx);
        let check = center(cx, "check-A");
        cx.simulate_click(check, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["C", "B"]);
        assert_eq!(view.read_with(cx, |v, _| v.done_titles()), ["A"]);
    }

    #[gpui::test]
    async fn mouse_drag_down_takes_the_lower_place(cx: &mut TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton};
        let s = setup(cx, None);
        let today = s.deps.engine.today();
        for title in ["A", "B", "C"] {
            s.deps.engine.add_task(title, today).unwrap();
        }
        let (view, cx) = open_tasks(cx, &s);
        draw(cx);

        // Drag A down onto C.
        let (from, to) = (center(cx, "row-A"), center(cx, "row-C"));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(
            point(from.x, from.y + px(8.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["B", "C", "A"]);
    }

    #[gpui::test]
    async fn escape_cancels_rename(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = &s.deps.engine;
        let t = e.add_task("Old", e.today()).unwrap();
        let (view, cx) = open_tasks(cx, &s);
        cx.update(|window, cx| view.update(cx, |v, cx| v.start_rename(t.id, window, cx)));
        assert!(view.read_with(cx, |v, _| v.renaming()));
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("New");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!view.read_with(cx, |v, _| v.renaming()));
        assert_eq!(e.tasks_on(e.today()).unwrap()[0].title, "Old");
        assert_eq!(view.read_with(cx, |v, _| v.open_titles()), ["Old"]);
    }

    #[gpui::test]
    async fn picking_a_day_past_the_week_lists_it_under_later(cx: &mut TestAppContext) {
        use gpui_component::date_picker::DateTime as PickedDateTime;
        let s = setup(cx, None);
        let e = &s.deps.engine;
        let today = e.today();
        let t = e.add_task("Renew passport", today).unwrap();
        let (view, cx) = open_tasks(cx, &s);

        // "Pick day..." opens the details, where the date picker is.
        cx.update(|window, cx| view.update(cx, |v, cx| v.pick_day(t.id, window, cx)));
        let picker = view
            .read_with(cx, |v, _| v.picker(t.id))
            .expect("details open with a picker");
        let far = today.checked_add(30.days()).unwrap();
        // What a click on a calendar day emits.
        picker.update(cx, |_, cx| {
            cx.emit(DatePickerEvent::Change(PickedDateTime::from(
                far.at(0, 0, 0, 0),
            )))
        });
        cx.run_until_parked();

        assert!(view.read_with(cx, |v, _| v.open_titles()).is_empty());
        assert_eq!(e.tasks_on(far).unwrap()[0].title, "Renew passport");
        assert_eq!(
            view.read_with(cx, |v, _| v.later_titles()),
            ["Renew passport"]
        );
        view.update(cx, |v, cx| v.set_mode(TasksMode::Upcoming, cx));
        draw(cx);
        assert!(cx.debug_bounds("row-Renew passport").is_some());

        // A past day is refused.
        let yesterday = today.checked_sub(1.day()).unwrap();
        view.update(cx, |v, cx| v.move_to_day(t.id, yesterday, cx));
        cx.run_until_parked();
        assert_eq!(e.tasks_on(far).unwrap().len(), 1);
        assert!(view.read_with(cx, |v, _| v.error_text()).is_some());
    }

    #[gpui::test]
    async fn rows_render_in_every_state(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        e.tick().await.unwrap();
        let carried = e.add_task("Carried", e.today()).unwrap();
        s.clock.advance(1.day());
        e.tick().await.unwrap();
        let today = e.today();
        let done = e.add_task("Done", today).unwrap();
        e.complete_task(done.id).unwrap();
        let renamed = e.add_task("Renaming", today).unwrap();
        let later = e
            .add_task("Later", today.checked_add(2.days()).unwrap())
            .unwrap();
        let (view, cx) = open_tasks(cx, &s);
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.toggle_details(carried.id, window, cx);
                v.toggle_details(done.id, window, cx);
                v.start_rename(renamed.id, window, cx);
            })
        });
        draw(cx);
        for selector in ["row-Carried", "row-Done", "row-Renaming"] {
            assert!(cx.debug_bounds(selector).is_some(), "{selector}");
        }
        view.update(cx, |v, cx| v.set_mode(TasksMode::Upcoming, cx));
        cx.update(|window, cx| view.update(cx, |v, cx| v.toggle_details(later.id, window, cx)));
        draw(cx);
        assert!(cx.debug_bounds("row-Later").is_some());
        assert!(
            cx.debug_bounds("row-Carried").is_none(),
            "Today rows are not drawn"
        );
    }

    #[gpui::test]
    async fn empty_today_shows_empty_state_selector(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let (_view, cx) = open_tasks(cx, &s);
        draw(cx);
        assert!(cx.debug_bounds("today-empty").is_some());
        assert!(cx.debug_bounds("today-add-bar").is_some());
    }

    #[gpui::test]
    async fn narrow_window_keeps_long_title_row_actions_bounded(cx: &mut TestAppContext) {
        use gpui::size;
        use gpui_component::Root;

        let s = setup(cx, None);
        let title = "A".repeat(140);
        s.deps
            .engine
            .add_task(&title, s.deps.engine.today())
            .unwrap();

        let deps = s.deps.clone();
        let handle = cx.open_window(size(px(760.), px(520.)), |window, cx| {
            let view = cx.new(|cx| TasksView::new(deps, window, cx));
            Root::new(view, window, cx)
        });
        let mut vcx = VisualTestContext::from_window(handle.into(), cx);
        vcx.run_until_parked();
        draw(&mut vcx);

        let sel = |prefix: &str| -> &'static str {
            Box::leak(format!("{prefix}-{title}").into_boxed_str())
        };
        let row = vcx
            .debug_bounds(sel("row"))
            .expect("row selector should be drawn");
        let check = vcx
            .debug_bounds(sel("check"))
            .expect("check selector should be drawn");
        let expand = vcx
            .debug_bounds(sel("expand"))
            .expect("expand selector should be drawn");
        let menu = vcx
            .debug_bounds(sel("menu"))
            .expect("menu selector should be drawn");

        assert!(row.size.width > px(0.));
        assert!(check.size.width > px(0.));
        assert!(expand.size.width > px(0.));
        assert!(menu.size.width > px(0.));
        assert!(expand.right() <= row.right());
        assert!(menu.right() <= row.right());
    }
}
