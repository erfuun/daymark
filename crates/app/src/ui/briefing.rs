//! The briefing screen: a briefing with the same sections as its Markdown (Done, Merged,
//! Carried over, Today, Waiting on you), **Copy as Markdown** and **Dismiss**, beside the list of
//! stored briefings, newest first. **Wrap up day** (in Today's header) shows today so far in the
//! same view, unsaved.
//!
//! A new day's briefing goes through [`BriefingInbox`] (Ruling 34). It never shows or raises
//! the window itself: an open window switches to it, and a hidden one (in the tray, minimized,
//! or not yet created after a login start) opens on it the next time it is shown or restored. Opening it records the
//! day as seen in the store, and a new run offers today's briefing again until it has been seen
//! (Ruling 35), so a restart before the first open does not lose the first screen.

use std::sync::Arc;
use std::time::Duration;

use daymark_core::{briefing_markdown, Briefing};
use gpui::{
    div, prelude::*, px, ClipboardItem, Context, EventEmitter, FontWeight, SharedString, Task,
    Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit_assets::IconName;
use jiff::civil::Date;

use super::primitives::{callout_banner, empty_state, section_header};
use super::{palette, UiDeps};
use crate::engine::Engine;
use crate::runtime::Rt;

/// How long "Copied" shows after Copy as Markdown.
const COPIED_FOR: Duration = Duration::from_secs(2);
/// Where GitHub data is missing; `briefing_markdown` writes it as `_GitHub unavailable_`.
const UNAVAILABLE: &str = "GitHub unavailable";
/// The wrap-up's title. It is never stored.
const WRAP_UP_TITLE: &str = "Wrap-up so far (not saved)";
/// Shown while no briefing is stored yet.
const NOTHING_YET: &str = "No briefing yet. One is built when the next day starts. \
                           Wrap up day, in Today, shows today so far.";

/// The heading over a briefing.
fn briefing_title(briefing: &Briefing, kind: BriefingKind) -> String {
    match kind {
        BriefingKind::Saved => format!("Briefing — {}", briefing.day),
        BriefingKind::WrapUp => WRAP_UP_TITLE.to_string(),
    }
}

/// A new day's briefing on its way to the main window, and whether that window is on screen.
///
/// main.rs calls [`new_briefing`](Self::new_briefing) from the tick loop and
/// [`set_main_visible`](Self::set_main_visible) when it shows the window; the window's close
/// handler marks it hidden. `MainWindow` observes it and takes the briefing once both hold.
#[derive(Debug, Default)]
pub struct BriefingInbox {
    pending: Option<Briefing>,
    main_visible: bool,
}

impl BriefingInbox {
    /// A new day's briefing was built. It waits here until the main window is on screen.
    pub fn new_briefing(&mut self, briefing: Briefing, cx: &mut Context<Self>) {
        self.pending = Some(briefing);
        cx.notify();
    }

    /// The main window was shown (`true`) or hidden to the tray (`false`). A minimized window
    /// still counts as shown here; `MainWindow` checks that itself before it takes a briefing.
    pub fn set_main_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.main_visible = visible;
        cx.notify();
    }

    /// Hands the waiting briefing over, if the main window is on screen.
    pub(super) fn take_if_visible(&mut self) -> Option<Briefing> {
        if self.main_visible {
            self.pending.take()
        } else {
            None
        }
    }

    /// Offers today's stored briefing again if the user has not seen it: it was built by an
    /// earlier run (in the tray) that ended before the window was opened. main.rs calls this
    /// after a run's first tick when that tick built nothing. Older days are never offered,
    /// and a briefing already waiting is kept.
    pub fn restore_unseen(&mut self, engine: Arc<Engine>, rt: Rt, cx: &mut Context<Self>) {
        let load = rt.run(async move { engine.unseen_briefing_today() });
        cx.spawn(async move |this, cx| {
            let unseen = match load.await {
                Ok(Ok(unseen)) => unseen,
                Ok(Err(e)) => {
                    tracing::warn!("could not check for an unseen briefing: {e}");
                    None
                }
                Err(e) => {
                    tracing::error!("unseen briefing: {e}");
                    None
                }
            };
            let Some(briefing) = unseen else {
                return;
            };
            let _ = this.update(cx, |inbox, cx| {
                if inbox.pending.is_none() {
                    tracing::info!("today's briefing ({}) has not been seen yet", briefing.day);
                    inbox.new_briefing(briefing, cx);
                }
            });
        })
        .detach();
    }

    /// Forgets the waiting briefing (Dismiss).
    pub(super) fn clear(&mut self) {
        self.pending = None;
    }
}

#[cfg(test)]
impl BriefingInbox {
    /// Whether the main window is on screen.
    pub fn main_visible(&self) -> bool {
        self.main_visible
    }

    /// The briefing waiting for the main window, if any.
    pub fn pending(&self) -> Option<&Briefing> {
        self.pending.as_ref()
    }
}

/// What a section says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    /// One line per item.
    Lines(Vec<String>),
    /// Nothing in it (`_None_` in the Markdown).
    Empty,
    /// GitHub was unavailable.
    Unavailable,
    /// A single line of text.
    Text(String),
}

/// One section of a briefing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    pub title: &'static str,
    pub body: Body,
}

/// The sections of `b`, exactly as `briefing_markdown` writes them (a test checks it), so the
/// screen and Copy as Markdown always agree.
pub(crate) fn sections(b: &Briefing) -> Vec<Part> {
    fn list(lines: Vec<String>) -> Body {
        if lines.is_empty() {
            Body::Empty
        } else {
            Body::Lines(lines)
        }
    }

    let done = list(b.completed.iter().map(|t| t.title.clone()).collect());
    let merged = match &b.merged {
        None => Body::Unavailable,
        Some(m) => list(
            m.iter()
                .map(|p| format!("{}#{} {}", p.repo, p.number, p.title))
                .collect(),
        ),
    };
    let carried = list(
        b.carried_over
            .iter()
            .map(|t| {
                if t.carried_over > 0 {
                    format!("{} (×{})", t.title, t.carried_over)
                } else {
                    t.title.clone()
                }
            })
            .collect(),
    );
    let today = list(b.today.iter().map(|t| t.title.clone()).collect());

    // Ruling 9: "unavailable" only when neither figure is known; otherwise the known ones.
    let mut known = Vec::new();
    if let Some(n) = b.waiting_count {
        known.push(format!("{n} items"));
    }
    if let Some(prs) = &b.failing_prs {
        known.push(format!("{} of your PRs failing CI", prs.len()));
    }
    let waiting = if known.is_empty() {
        Body::Unavailable
    } else {
        Body::Text(known.join(" · "))
    };

    vec![
        Part {
            title: "Done",
            body: done,
        },
        Part {
            title: "Merged",
            body: merged,
        },
        Part {
            title: "Carried over",
            body: carried,
        },
        Part {
            title: "Today",
            body: today,
        },
        Part {
            title: "Waiting on you",
            body: waiting,
        },
    ]
}

/// Which briefing is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BriefingKind {
    /// A stored briefing: the new day's, or one picked from the history.
    Saved,
    /// Wrap up day: today so far, built on request and never stored.
    WrapUp,
}

/// Emitted by Dismiss. The main window goes to Today.
pub struct BriefingDismissed;

/// The stored days, newest first.
enum Days {
    Loading,
    Loaded(Vec<Date>),
    Failed(SharedString),
}

/// The right-hand side.
enum Shown {
    /// Nothing picked yet (no briefing stored).
    Nothing,
    Loading,
    Briefing {
        briefing: Briefing,
        kind: BriefingKind,
    },
    /// A briefing that could not be loaded or built, shown in its place.
    Failed(SharedString),
}

/// The Briefings section.
pub struct BriefingView {
    deps: UiDeps,
    days: Days,
    /// Numbers history loads; only the latest is applied.
    days_gen: u64,
    shown: Shown,
    /// Numbers what is shown; a slower earlier load never replaces a later choice.
    shown_gen: u64,
    /// The history entry picked (`None` for the wrap-up).
    selected: Option<Date>,
    copied: bool,
    _copied_reset: Option<Task<()>>,
}

impl EventEmitter<BriefingDismissed> for BriefingView {}

impl BriefingView {
    /// Creates the view and starts loading the history.
    pub fn new(deps: UiDeps, cx: &mut Context<Self>) -> BriefingView {
        let mut view = BriefingView {
            deps,
            days: Days::Loading,
            days_gen: 0,
            shown: Shown::Nothing,
            shown_gen: 0,
            selected: None,
            copied: false,
            _copied_reset: None,
        };
        view.reload_days(cx);
        view
    }

    /// Re-reads the list of stored days. With nothing shown yet, the newest one opens.
    pub fn reload_days(&mut self, cx: &mut Context<Self>) {
        self.days_gen += 1;
        let generation = self.days_gen;
        let engine = self.deps.engine.clone();
        let load = self.deps.rt.run(async move { engine.briefing_days() });
        cx.spawn(async move |this, cx| {
            let days = match load.await {
                Ok(Ok(days)) => Days::Loaded(days),
                Ok(Err(e)) => {
                    tracing::warn!("could not list the stored briefings: {e}");
                    Days::Failed(format!("Could not list past briefings: {e}").into())
                }
                Err(e) => {
                    tracing::error!("briefing history: {e}");
                    Days::Failed(format!("Could not list past briefings: {e}").into())
                }
            };
            let _ = this.update(cx, |this, cx| {
                if this.days_gen != generation {
                    return;
                }
                let newest = match &days {
                    Days::Loaded(days) => days.first().copied(),
                    _ => None,
                };
                this.days = days;
                if let (Shown::Nothing, Some(day)) = (&this.shown, newest) {
                    this.select_day(day, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `briefing` as it is (a new day's briefing, already in hand).
    pub fn show(&mut self, briefing: Briefing, kind: BriefingKind, cx: &mut Context<Self>) {
        self.begin(cx);
        self.selected = (kind == BriefingKind::Saved).then_some(briefing.day);
        self.shown = Shown::Briefing { briefing, kind };
        cx.notify();
    }

    /// Loads and shows the briefing stored for `day`. One that cannot be read shows its error
    /// in its place; the list stays.
    pub fn select_day(&mut self, day: Date, cx: &mut Context<Self>) {
        let generation = self.begin(cx);
        self.selected = Some(day);
        self.shown = Shown::Loading;
        let engine = self.deps.engine.clone();
        let load = self.deps.rt.run(async move { engine.briefing(day) });
        cx.spawn(async move |this, cx| {
            let shown = match load.await {
                Ok(Ok(Some(briefing))) => Shown::Briefing {
                    briefing,
                    kind: BriefingKind::Saved,
                },
                Ok(Ok(None)) => Shown::Failed(format!("No briefing is stored for {day}.").into()),
                Ok(Err(e)) => {
                    tracing::warn!("could not load the briefing for {day}: {e}");
                    Shown::Failed(format!("Could not load the briefing for {day}: {e}").into())
                }
                Err(e) => {
                    tracing::error!("briefing for {day}: {e}");
                    Shown::Failed(format!("Could not load the briefing for {day}: {e}").into())
                }
            };
            let _ = this.update(cx, |this, cx| this.apply(generation, shown, cx));
        })
        .detach();
    }

    /// Wrap up day: builds today so far and shows it. Nothing is stored.
    pub fn wrap_up(&mut self, cx: &mut Context<Self>) {
        let generation = self.begin(cx);
        self.selected = None;
        self.shown = Shown::Loading;
        let engine = self.deps.engine.clone();
        let build = self.deps.rt.run(async move { engine.wrap_up().await });
        cx.spawn(async move |this, cx| {
            let shown = match build.await {
                Ok(Ok(briefing)) => Shown::Briefing {
                    briefing,
                    kind: BriefingKind::WrapUp,
                },
                Ok(Err(e)) => {
                    tracing::warn!("wrap-up failed: {e}");
                    Shown::Failed(format!("Could not build the wrap-up: {e}").into())
                }
                Err(e) => {
                    tracing::error!("wrap-up: {e}");
                    Shown::Failed(format!("Could not build the wrap-up: {e}").into())
                }
            };
            let _ = this.update(cx, |this, cx| this.apply(generation, shown, cx));
        })
        .detach();
    }

    /// Starts showing something new: later results win, and "Copied" goes.
    fn begin(&mut self, cx: &mut Context<Self>) -> u64 {
        self.shown_gen += 1;
        self.copied = false;
        self._copied_reset = None;
        cx.notify();
        self.shown_gen
    }

    fn apply(&mut self, generation: u64, shown: Shown, cx: &mut Context<Self>) {
        if generation == self.shown_gen {
            self.shown = shown;
            cx.notify();
        }
    }

    /// Writes exactly `briefing_markdown` of the briefing on screen to the clipboard.
    pub fn copy_markdown(&mut self, cx: &mut Context<Self>) {
        let Shown::Briefing { briefing, .. } = &self.shown else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(briefing_markdown(briefing)));
        self.copied = true;
        self._copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        cx.emit(BriefingDismissed);
    }

    fn dismiss_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().debug_selector(|| "briefing-dismiss".into()).child(
            Button::new("briefing-dismiss")
                .primary()
                .small()
                .label("Dismiss")
                .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
        )
    }

    fn render_history(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let list = match &self.days {
            Days::Loading => div()
                .px_2p5()
                .text_size(px(12.5))
                .text_color(p.muted)
                .child("Loading…")
                .into_any_element(),
            Days::Failed(e) => div()
                .debug_selector(|| "history-error".into())
                .px_2p5()
                .text_size(px(12.5))
                .text_color(p.danger)
                .child(e.clone())
                .into_any_element(),
            Days::Loaded(days) if days.is_empty() => div()
                .px_2p5()
                .text_size(px(12.5))
                .text_color(p.muted)
                .child("None yet. The first one is built when the next day starts.")
                .into_any_element(),
            Days::Loaded(days) => v_flex()
                .gap_0p5()
                .children(days.iter().map(|&day| {
                    let selected = self.selected == Some(day);
                    h_flex()
                        .debug_selector(move || format!("history-{day}"))
                        .id(SharedString::from(format!("history-{day}")))
                        .items_center()
                        .gap_2()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .text_size(px(13.))
                        .text_color(if selected { p.text } else { p.muted })
                        .cursor_pointer()
                        .when(selected, |d| d.bg(p.active).font_weight(FontWeight::MEDIUM))
                        .hover(move |s| s.bg(p.hover))
                        .child(
                            div()
                                .w(px(2.))
                                .h(px(14.))
                                .rounded_full()
                                .flex_shrink_0()
                                .when(selected, |bar| bar.bg(p.accent)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(day.strftime("%a %-d %b %Y").to_string()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.select_day(day, cx)))
                }))
                .into_any_element(),
        };
        v_flex()
            .w(px(200.))
            .h_full()
            .flex_none()
            .p_3()
            .gap_1()
            .border_r_1()
            .border_color(p.border)
            .child(
                div()
                    .px_2p5()
                    .py_1()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.muted)
                    .child("PAST BRIEFINGS"),
            )
            .child(list)
    }

    fn render_briefing(
        &self,
        briefing: &Briefing,
        kind: BriefingKind,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let title = briefing_title(briefing, kind);
        let subtitle = briefing.day.strftime("%A %-d %B").to_string();
        v_flex()
            .gap_5()
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_2p5()
                            .min_w_0()
                            .child(
                                div()
                                    .debug_selector(|| "briefing-title".into())
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .when(self.copied, |row| {
                                row.child(
                                    h_flex()
                                        .debug_selector(|| "briefing-copied".into())
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(p.success.alpha(0.30))
                                        .bg(p.success.alpha(0.10))
                                        .text_size(px(11.5))
                                        .text_color(p.success)
                                        .child(
                                            Icon::new(IconName::Check)
                                                .size(px(12.))
                                                .text_color(p.success),
                                        )
                                        .child("Copied"),
                                )
                            })
                            .child(
                                div().debug_selector(|| "briefing-copy".into()).child(
                                    Button::new("briefing-copy")
                                        .outline()
                                        .small()
                                        .icon(Icon::new(IconName::Copy).size(px(13.)))
                                        .label("Copy as Markdown")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.copy_markdown(cx)),
                                        ),
                                ),
                            )
                            .child(self.dismiss_button(cx)),
                    ),
            )
            .children(sections(briefing).into_iter().map(|part| {
                let title = part.title;
                let bullet_color = match title {
                    "Done" | "Merged" => p.success,
                    _ => p.accent,
                };
                let body = match part.body {
                    Body::Lines(lines) => v_flex()
                        .gap_1p5()
                        .children(lines.into_iter().map(move |line| {
                            let selector = format!("{title}: {line}");
                            h_flex()
                                .debug_selector(move || selector)
                                .items_start()
                                .gap_2p5()
                                .child(
                                    div()
                                        .mt(px(7.))
                                        .size(px(5.))
                                        .rounded_full()
                                        .bg(bullet_color)
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(13.5))
                                        .text_color(p.text)
                                        .child(line),
                                )
                        }))
                        .into_any_element(),
                    Body::Empty => div()
                        .text_size(px(13.))
                        .italic()
                        .text_color(p.muted)
                        .child("None")
                        .into_any_element(),
                    Body::Unavailable => div()
                        .debug_selector(move || format!("unavailable-{title}"))
                        .text_size(px(13.))
                        .italic()
                        .text_color(p.muted)
                        .child(UNAVAILABLE)
                        .into_any_element(),
                    Body::Text(text) => {
                        let selector = format!("{title}: {text}");
                        div()
                            .debug_selector(move || selector)
                            .text_size(px(13.5))
                            .text_color(p.text)
                            .child(text)
                            .into_any_element()
                    }
                };
                v_flex()
                    .gap_2()
                    .child(section_header(title, None, cx))
                    .child(body)
            }))
    }
}

impl Render for BriefingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let content = match &self.shown {
            Shown::Nothing => empty_state(
                IconName::FileText,
                "No briefing yet",
                Some(NOTHING_YET.into()),
                cx,
            )
            .into_any_element(),
            Shown::Loading => div()
                .text_size(px(13.))
                .text_color(p.muted)
                .child("Loading…")
                .into_any_element(),
            Shown::Failed(e) => v_flex()
                .gap_3()
                .items_start()
                .child(
                    callout_banner(e.clone(), p.danger, cx)
                        .debug_selector(|| "briefing-error".into()),
                )
                .child(self.dismiss_button(cx))
                .into_any_element(),
            Shown::Briefing { briefing, kind } => {
                self.render_briefing(briefing, *kind, cx).into_any_element()
            }
        };
        h_flex()
            .size_full()
            .items_start()
            .child(self.render_history(cx))
            .child(
                div()
                    .id("briefing-scroll")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .child(v_flex().max_w(px(720.)).p_6().gap_5().child(content)),
            )
    }
}

// Test-only views of what is on screen.
#[cfg(test)]
impl BriefingView {
    pub fn history(&self) -> Result<Vec<Date>, String> {
        match &self.days {
            Days::Loaded(days) => Ok(days.clone()),
            Days::Failed(e) => Err(e.to_string()),
            Days::Loading => Err("loading".into()),
        }
    }

    fn shown_briefing(&self) -> Option<(&Briefing, BriefingKind)> {
        match &self.shown {
            Shown::Briefing { briefing, kind } => Some((briefing, *kind)),
            _ => None,
        }
    }

    pub fn shown_day(&self) -> Option<Date> {
        self.shown_briefing().map(|(b, _)| b.day)
    }

    pub fn shown_kind(&self) -> Option<BriefingKind> {
        self.shown_briefing().map(|(_, k)| k)
    }

    pub fn shown_title(&self) -> Option<String> {
        self.shown_briefing()
            .map(|(b, kind)| briefing_title(b, kind))
    }

    pub fn error_text(&self) -> Option<String> {
        match &self.shown {
            Shown::Failed(e) => Some(e.to_string()),
            _ => None,
        }
    }

    pub fn selected_day(&self) -> Option<Date> {
        self.selected
    }
}

#[cfg(test)]
mod tests {
    use daymark_core::github::{CiState, MergedPr, PullRequest, RepoRef, ReviewState};
    use daymark_core::{briefing_markdown, TaskLine};
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
    use jiff::civil::date;
    use jiff::{Timestamp, ToSpan};

    use super::*;
    use crate::engine::testutil::{harness_no_github_in, Harness, DAY1, DB_FILE};
    use crate::ui::main_window::{MainWindow, Section};
    use crate::ui::test_support::{center, draw, open, setup, setup_from, Setup};
    use crate::window::show_window;

    /// `debug_bounds` takes `&'static str`.
    fn sel(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn ts(s: i64) -> Timestamp {
        Timestamp::from_second(s).unwrap()
    }

    fn line(title: &str, carried_over: u32) -> TaskLine {
        TaskLine {
            title: title.into(),
            carried_over,
        }
    }

    /// A briefing with every section filled, GitHub included.
    fn full_briefing() -> Briefing {
        Briefing {
            day: date(2026, 3, 3),
            since: ts(0),
            until: ts(1),
            completed: vec![line("Write ADRs", 0)],
            merged: Some(vec![MergedPr {
                repo: RepoRef::parse("acme/api").unwrap(),
                number: 12,
                title: "Add health check".into(),
                url: String::new(),
                merged_at: ts(0),
            }]),
            carried_over: vec![line("Fix flaky test", 2)],
            today: vec![line("Fix flaky test", 2), line("Review PR", 0)],
            waiting_count: Some(3),
            failing_prs: Some(vec![PullRequest {
                repo: RepoRef::parse("acme/api").unwrap(),
                number: 1,
                title: "PR 1".into(),
                url: String::new(),
                draft: false,
                ci: CiState::Failing,
                review: ReviewState::None,
                mergeable: None,
                updated_at: ts(0),
            }]),
        }
    }

    /// Day 1: the first tick sets the marker, "Write ADRs" is done and "Fix flaky test" open.
    async fn day_one(s: &Setup) {
        let e = &s.deps.engine;
        assert!(e.tick().await.unwrap().is_none());
        let done = e.add_task("Write ADRs", e.today()).unwrap();
        e.add_task("Fix flaky test", e.today()).unwrap();
        e.complete_task(done.id).unwrap();
    }

    /// The next day's tick, as the app's tick loop runs it.
    async fn next_day(s: &Setup) -> Briefing {
        s.clock.advance(1.day());
        s.deps
            .engine
            .tick()
            .await
            .unwrap()
            .expect("a new day's briefing")
    }

    fn open_main<'a>(
        cx: &'a mut TestAppContext,
        s: &Setup,
    ) -> (Entity<MainWindow>, &'a mut VisualTestContext) {
        let deps = s.deps.clone();
        let (main, vcx) = open(cx, move |window, cx| MainWindow::new(deps, window, cx));
        vcx.run_until_parked();
        (main, vcx)
    }

    fn open_view<'a>(
        cx: &'a mut TestAppContext,
        s: &Setup,
    ) -> (Entity<BriefingView>, &'a mut VisualTestContext) {
        let deps = s.deps.clone();
        let (view, vcx) = open(cx, move |_, cx| BriefingView::new(deps, cx));
        vcx.run_until_parked();
        (view, vcx)
    }

    /// What `show_main` in main.rs does: tray Open, a second launch, a normal startup.
    fn show_main(s: &Setup, cx: &mut VisualTestContext) {
        let inbox = s.deps.inbox.clone();
        cx.update(|window, cx| {
            show_window(window);
            inbox.update(cx, |i, cx| i.set_main_visible(true, cx));
        });
        cx.run_until_parked();
    }

    /// What the tick loop in main.rs does with `Some(briefing)`.
    fn deliver(s: &Setup, b: Briefing, cx: &mut VisualTestContext) {
        s.deps.inbox.update(cx, |i, cx| i.new_briefing(b, cx));
        cx.run_until_parked();
    }

    fn section(main: &Entity<MainWindow>, cx: &mut VisualTestContext) -> Section {
        main.read_with(cx, |m, _| m.section())
    }

    fn visible(s: &Setup, cx: &mut VisualTestContext) -> bool {
        s.deps.inbox.read_with(cx, |i, _| i.main_visible())
    }

    fn pending(s: &Setup, cx: &mut VisualTestContext) -> Option<Briefing> {
        s.deps.inbox.read_with(cx, |i, _| i.pending().cloned())
    }

    /// Ruling 34: a briefing built while the window is in the tray does not pop it up. It waits,
    /// and the next open starts on it.
    #[gpui::test]
    async fn new_day_opens_briefing(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        day_one(&s).await;
        let (main, cx) = open_main(cx, &s);
        show_main(&s, cx);
        assert!(visible(&s, cx));
        // Closed to the tray.
        assert!(!cx.simulate_close(), "closing hides the window");
        cx.run_until_parked();
        assert!(!visible(&s, cx));

        let b = next_day(&s).await;
        deliver(&s, b.clone(), cx);
        assert!(!visible(&s, cx), "the window stays in the tray");
        assert_eq!(pending(&s, cx), Some(b.clone()));
        assert_eq!(section(&main, cx), Section::Today);

        // Tray, Open.
        show_main(&s, cx);
        assert_eq!(section(&main, cx), Section::Briefings);
        assert_eq!(pending(&s, cx), None);
        let view = main.read_with(cx, |m, _| m.briefing_view());
        assert_eq!(view.read_with(cx, |v, _| v.shown_day()), Some(b.day));
        draw(cx);
        assert!(cx.debug_bounds("Done: Write ADRs").is_some());
        assert!(cx
            .debug_bounds("Carried over: Fix flaky test (×1)")
            .is_some());
    }

    /// After a login start the window does not exist yet; its first open starts on the briefing.
    #[gpui::test]
    async fn briefing_waits_for_the_first_open_after_a_login_start(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        day_one(&s).await;
        let b = next_day(&s).await;
        s.deps
            .inbox
            .update(cx, |i, cx| i.new_briefing(b.clone(), cx));
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "no window was opened");

        let (main, cx) = open_main(cx, &s);
        assert_eq!(pending(&s, cx), Some(b.clone()));
        show_main(&s, cx);
        assert_eq!(section(&main, cx), Section::Briefings);
        assert_eq!(pending(&s, cx), None);
        draw(cx);
        assert!(cx.debug_bounds("Done: Write ADRs").is_some());
    }

    /// While the window is on screen, a new day's briefing replaces the section shown.
    #[gpui::test]
    async fn new_day_while_open_switches_to_briefing(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        day_one(&s).await;
        let (main, cx) = open_main(cx, &s);
        show_main(&s, cx);
        main.update(cx, |m, cx| m.show_section(Section::Board, cx));
        cx.run_until_parked();

        let b = next_day(&s).await;
        deliver(&s, b.clone(), cx);
        assert!(visible(&s, cx));
        assert_eq!(section(&main, cx), Section::Briefings);
        assert_eq!(pending(&s, cx), None);
        draw(cx);
        assert!(cx.debug_bounds("Done: Write ADRs").is_some());
    }

    #[gpui::test]
    async fn dismiss_goes_to_today(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        day_one(&s).await;
        let (main, cx) = open_main(cx, &s);
        show_main(&s, cx);
        let b = next_day(&s).await;
        deliver(&s, b, cx);
        assert_eq!(section(&main, cx), Section::Briefings);

        draw(cx);
        let at = center(cx, "briefing-dismiss");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(section(&main, cx), Section::Today);
        assert_eq!(pending(&s, cx), None);
    }

    #[gpui::test]
    async fn copy_writes_exact_markdown(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let (view, cx) = open_view(cx, &s);
        let b = full_briefing();
        view.update(cx, |v, cx| v.show(b.clone(), BriefingKind::Saved, cx));
        draw(cx);
        assert!(cx.debug_bounds("briefing-copied").is_none());

        let at = center(cx, "briefing-copy");
        cx.simulate_click(at, Modifiers::none());
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()),
            Some(briefing_markdown(&b))
        );
        draw(cx);
        assert!(cx.debug_bounds("briefing-copied").is_some());
    }

    #[gpui::test]
    async fn briefing_renders_sections_and_copy_state(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let (view, cx) = open_view(cx, &s);
        let b = full_briefing();
        view.update(cx, |v, cx| v.show(b, BriefingKind::Saved, cx));
        draw(cx);

        assert!(cx.debug_bounds("briefing-title").is_some());
        assert!(cx.debug_bounds("briefing-copy").is_some());
        assert!(cx.debug_bounds("briefing-dismiss").is_some());
        assert!(cx.debug_bounds("briefing-copied").is_none());
        assert!(cx.debug_bounds("Done: Write ADRs").is_some());
        assert!(cx
            .debug_bounds("Merged: acme/api#12 Add health check")
            .is_some());
        assert!(cx
            .debug_bounds("Carried over: Fix flaky test (×2)")
            .is_some());
        assert!(cx.debug_bounds("Today: Review PR").is_some());
        assert!(cx
            .debug_bounds("Waiting on you: 3 items · 1 of your PRs failing CI")
            .is_some());

        let at = center(cx, "briefing-copy");
        cx.simulate_click(at, Modifiers::none());
        draw(cx);
        assert!(cx.debug_bounds("briefing-copied").is_some());
    }

    #[gpui::test]
    async fn history_lists_days_newest_first(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let e = s.deps.engine.clone();
        assert!(e.tick().await.unwrap().is_none());
        let mut days = Vec::new();
        for _ in 0..3 {
            s.clock.advance(1.day());
            days.push(e.tick().await.unwrap().expect("briefing").day);
        }
        days.reverse();

        let (main, cx) = open_main(cx, &s);
        main.update(cx, |m, cx| m.show_section(Section::Briefings, cx));
        cx.run_until_parked();
        let view = main.read_with(cx, |m, _| m.briefing_view());
        assert_eq!(view.read_with(cx, |v, _| v.history()), Ok(days.clone()));
        // The newest is shown first.
        assert_eq!(view.read_with(cx, |v, _| v.shown_day()), Some(days[0]));

        draw(cx);
        let ys: Vec<_> = days
            .iter()
            .map(|d| {
                cx.debug_bounds(sel(format!("history-{d}")))
                    .unwrap_or_else(|| panic!("history-{d} drawn"))
                    .origin
                    .y
            })
            .collect();
        assert!(ys.windows(2).all(|w| w[0] < w[1]), "newest on top: {ys:?}");

        // Selecting one renders it.
        let at = center(cx, sel(format!("history-{}", days[1])));
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.shown_day()), Some(days[1]));
        assert_eq!(
            view.read_with(cx, |v, _| v.shown_title()),
            Some(format!("Briefing — {}", days[1]))
        );
        assert_eq!(
            view.read_with(cx, |v, _| v.shown_kind()),
            Some(BriefingKind::Saved)
        );
    }

    #[gpui::test]
    async fn wrap_up_not_stored(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        day_one(&s).await;
        let morning = next_day(&s).await;
        let e = s.deps.engine.clone();
        let t = e.add_task("Ship it", e.today()).unwrap();
        s.clock.advance(1.hour());
        e.complete_task(t.id).unwrap();
        // The wrap-up's window ends at "now", exclusive.
        s.clock.advance(1.minute());
        let days_before = e.briefing_days().unwrap();

        let (main, cx) = open_main(cx, &s);
        draw(cx);
        let at = center(cx, "wrap-up");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();

        assert_eq!(section(&main, cx), Section::Briefings);
        let view = main.read_with(cx, |m, _| m.briefing_view());
        assert_eq!(
            view.read_with(cx, |v, _| v.shown_kind()),
            Some(BriefingKind::WrapUp)
        );
        assert_eq!(view.read_with(cx, |v, _| v.shown_day()), Some(e.today()));
        assert_eq!(
            view.read_with(cx, |v, _| v.shown_title()).as_deref(),
            Some("Wrap-up so far (not saved)")
        );
        draw(cx);
        assert!(cx.debug_bounds("Done: Ship it").is_some());
        assert!(cx.debug_bounds("Done: Write ADRs").is_none(), "yesterday's");

        // Nothing was stored: no new day, and today's morning briefing is untouched.
        assert_eq!(e.briefing_days().unwrap(), days_before);
        assert_eq!(e.briefing(e.today()).unwrap(), Some(morning));
    }

    #[gpui::test]
    async fn github_unavailable_label(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let (view, cx) = open_view(cx, &s);
        let mut b = full_briefing();
        b.merged = None;
        b.waiting_count = None;
        b.failing_prs = None;
        view.update(cx, |v, cx| v.show(b.clone(), BriefingKind::Saved, cx));
        draw(cx);
        assert!(cx.debug_bounds("unavailable-Merged").is_some());
        assert!(cx.debug_bounds("unavailable-Waiting on you").is_some());

        // Ruling 9: a known figure shows; the label is only for when neither is known.
        b.merged = Some(vec![]);
        b.waiting_count = Some(3);
        view.update(cx, |v, cx| v.show(b.clone(), BriefingKind::Saved, cx));
        draw(cx);
        assert!(cx.debug_bounds("unavailable-Merged").is_none());
        assert!(cx.debug_bounds("unavailable-Waiting on you").is_none());
        assert!(cx.debug_bounds("Waiting on you: 3 items").is_some());
    }

    /// A store file with `good` briefings stored and raw `rows` written into its briefings table.
    fn store_with(good: &[Briefing], rows: &[(&str, &[u8])]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DB_FILE);
        {
            let store = daymark_store::Store::open(&path).unwrap();
            for b in good {
                store.put_briefing(b).unwrap();
            }
        }
        let db = redb::Database::open(&path).unwrap();
        let table: redb::TableDefinition<&str, &[u8]> = redb::TableDefinition::new("briefings");
        let tx = db.begin_write().unwrap();
        {
            let mut t = tx.open_table(table).unwrap();
            for (k, v) in rows {
                t.insert(*k, *v).unwrap();
            }
        }
        tx.commit().unwrap();
        dir
    }

    #[gpui::test]
    async fn undecodable_briefing_shows_inline_error(cx: &mut TestAppContext) {
        let mut good = full_briefing();
        good.day = date(2026, 3, 1);
        let dir = store_with(&[good.clone()], &[("2026-03-02", &[0xff, 0xff, 0xff])]);
        let s = setup_from(cx, harness_no_github_in(dir, DAY1));
        let (main, cx) = open_main(cx, &s);
        main.update(cx, |m, cx| m.show_section(Section::Briefings, cx));
        cx.run_until_parked();

        let view = main.read_with(cx, |m, _| m.briefing_view());
        let bad = date(2026, 3, 2);
        assert_eq!(
            view.read_with(cx, |v, _| v.history()),
            Ok(vec![bad, good.day])
        );
        // The newest is opened first and does not decode: its error shows, the list stays.
        assert_eq!(view.read_with(cx, |v, _| v.selected_day()), Some(bad));
        assert_eq!(view.read_with(cx, |v, _| v.shown_day()), None);
        let error = view.read_with(cx, |v, _| v.error_text()).expect("an error");
        assert!(error.contains("2026-03-02"), "{error}");
        draw(cx);
        assert!(cx.debug_bounds("briefing-error").is_some());
        assert!(cx.debug_bounds("history-2026-03-02").is_some());

        // The error has a way out too.
        let at = center(cx, "briefing-dismiss");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(section(&main, cx), Section::Today);
        main.update(cx, |m, cx| m.show_section(Section::Briefings, cx));
        cx.run_until_parked();
        draw(cx);

        let at = center(cx, "history-2026-03-01");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.shown_day()), Some(good.day));
        assert_eq!(view.read_with(cx, |v, _| v.error_text()), None);
    }

    /// The store's `briefing_days` fails on a key that is not a date (a known gap). The list's
    /// error shows in its place, and a new day's briefing still shows.
    #[gpui::test]
    async fn bad_briefing_key_shows_the_list_error(cx: &mut TestAppContext) {
        let dir = store_with(&[], &[("not-a-date", b"x")]);
        let s = setup_from(cx, harness_no_github_in(dir, DAY1));
        let (main, cx) = open_main(cx, &s);
        show_main(&s, cx);
        main.update(cx, |m, cx| m.show_section(Section::Briefings, cx));
        cx.run_until_parked();
        let view = main.read_with(cx, |m, _| m.briefing_view());
        assert!(view.read_with(cx, |v, _| v.history()).is_err());
        draw(cx);
        assert!(cx.debug_bounds("history-error").is_some());

        let b = full_briefing();
        deliver(&s, b.clone(), cx);
        assert_eq!(section(&main, cx), Section::Briefings);
        assert_eq!(view.read_with(cx, |v, _| v.shown_day()), Some(b.day));
        draw(cx);
        assert!(cx.debug_bounds("history-error").is_some());
        assert!(cx.debug_bounds("Done: Write ADRs").is_some());
    }

    /// A minimized window is not on screen: the briefing waits, unseen, and opens when the
    /// window is restored from the taskbar (an activation, no `show_main`) or shown.
    #[gpui::test]
    async fn minimized_window_keeps_the_briefing_pending(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        let s = setup(cx, None);
        day_one(&s).await;
        let (main, cx) = open_main(cx, &s);
        show_main(&s, cx);
        let minimized = Rc::new(Cell::new(false));
        let probe = minimized.clone();
        main.update(cx, |m, _| {
            m.set_minimized_probe(Rc::new(move |_: &gpui::Window| probe.get()))
        });

        // Minimized: it loses activation and is iconic.
        minimized.set(true);
        cx.deactivate_window();
        let b = next_day(&s).await;
        deliver(&s, b.clone(), cx);
        assert_eq!(pending(&s, cx), Some(b.clone()), "waits while minimized");
        assert_eq!(section(&main, cx), Section::Today);
        assert_eq!(
            s.deps.engine.unseen_briefing_today().unwrap(),
            Some(b.clone()),
            "not marked seen"
        );

        // Restored from the taskbar: Windows restores and activates it.
        minimized.set(false);
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert_eq!(section(&main, cx), Section::Briefings);
        assert_eq!(pending(&s, cx), None);
        assert_eq!(s.deps.engine.unseen_briefing_today().unwrap(), None);
    }

    /// Tray Open on a minimized window restores it (`show_window`) and opens the briefing.
    #[gpui::test]
    async fn tray_open_on_a_minimized_window_opens_the_briefing(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        let s = setup(cx, None);
        day_one(&s).await;
        let (main, cx) = open_main(cx, &s);
        show_main(&s, cx);
        let minimized = Rc::new(Cell::new(true));
        let probe = minimized.clone();
        main.update(cx, |m, _| {
            m.set_minimized_probe(Rc::new(move |_: &gpui::Window| probe.get()))
        });
        cx.deactivate_window();
        let b = next_day(&s).await;
        deliver(&s, b.clone(), cx);
        assert_eq!(pending(&s, cx), Some(b));

        // `show_window` answers an iconic window with SW_RESTORE.
        minimized.set(false);
        show_main(&s, cx);
        assert_eq!(section(&main, cx), Section::Briefings);
        assert_eq!(pending(&s, cx), None);
    }

    /// Later on day 2 (`DAY1` plus a day is 09:00): the app has restarted.
    const DAY2_LATER: &str = "2026-03-03T09:05:00+03:30[Asia/Tehran]";

    /// A store file in which day 2's briefing was built (by a run that stayed in the tray),
    /// and `seen` says whether the user then saw it. The engine is closed again, as by a
    /// restart.
    async fn briefed_store(seen: bool) -> (tempfile::TempDir, Briefing) {
        let h = harness_no_github_in(tempfile::tempdir().unwrap(), DAY1);
        let e = &h.engine;
        assert!(e.tick().await.unwrap().is_none());
        let done = e.add_task("Write ADRs", e.today()).unwrap();
        e.complete_task(done.id).unwrap();
        h.clock.advance(1.day());
        let b = e.tick().await.unwrap().expect("day 2's briefing");
        if seen {
            // What `MainWindow::take_briefing` records when it opens the briefing.
            e.mark_briefing_seen(b.day).unwrap();
        }
        let Harness { engine, _dir, .. } = h;
        drop(engine);
        (_dir, b)
    }

    /// What main.rs does after the first tick of a run, when that tick built nothing.
    fn restore_unseen(s: &Setup, cx: &mut TestAppContext) {
        let (engine, rt) = (s.deps.engine.clone(), s.deps.rt.clone());
        s.deps
            .inbox
            .update(cx, |i, cx| i.restore_unseen(engine, rt, cx));
        cx.run_until_parked();
    }

    /// Ruling 35: built while in the tray, then a restart before the first open. The first
    /// open of the day still starts on the briefing, and that is recorded.
    #[gpui::test]
    async fn unseen_briefing_is_the_first_screen_after_a_restart(cx: &mut TestAppContext) {
        let (dir, b) = briefed_store(false).await;
        let s = setup_from(cx, harness_no_github_in(dir, DAY2_LATER));
        assert!(
            s.deps.engine.tick().await.unwrap().is_none(),
            "already built"
        );
        restore_unseen(&s, cx);
        assert_eq!(
            s.deps.inbox.read_with(cx, |i, _| i.pending().cloned()),
            Some(b.clone())
        );

        let (main, cx) = open_main(cx, &s);
        assert_eq!(
            section(&main, cx),
            Section::Today,
            "not shown before the open"
        );
        show_main(&s, cx);
        assert_eq!(section(&main, cx), Section::Briefings);
        draw(cx);
        assert!(cx.debug_bounds("Done: Write ADRs").is_some());
        // Seen now: the next restart does not offer it again.
        assert_eq!(s.deps.engine.unseen_briefing_today().unwrap(), None);
    }

    /// Once seen, a restart opens on Today.
    #[gpui::test]
    async fn seen_briefing_is_not_the_first_screen_after_a_restart(cx: &mut TestAppContext) {
        let (dir, _) = briefed_store(true).await;
        let s = setup_from(cx, harness_no_github_in(dir, DAY2_LATER));
        assert!(s.deps.engine.tick().await.unwrap().is_none());
        restore_unseen(&s, cx);
        assert!(s.deps.inbox.read_with(cx, |i, _| i.pending().is_none()));

        let (main, cx) = open_main(cx, &s);
        show_main(&s, cx);
        assert_eq!(section(&main, cx), Section::Today);
    }

    /// The sections as Markdown, built only from what the view shows.
    fn as_markdown(b: &Briefing) -> String {
        let body = |part: &Part| match &part.body {
            Body::Lines(lines) => lines
                .iter()
                .map(|l| format!("- {l}"))
                .collect::<Vec<_>>()
                .join("\n"),
            Body::Empty => "_None_".to_string(),
            Body::Unavailable => "_GitHub unavailable_".to_string(),
            Body::Text(t) => t.clone(),
        };
        let parts: Vec<String> = sections(b)
            .iter()
            .map(|p| format!("## {}\n{}", p.title, body(p)))
            .collect();
        format!("# Briefing — {}\n\n{}\n", b.day, parts.join("\n\n"))
    }

    /// The view and Copy as Markdown always say the same thing.
    #[test]
    fn view_sections_match_the_markdown() {
        let full = full_briefing();
        let mut no_github = full.clone();
        no_github.merged = None;
        no_github.waiting_count = None;
        no_github.failing_prs = None;
        let mut no_waiting = full.clone();
        no_waiting.waiting_count = None;
        let mut no_failing = full.clone();
        no_failing.failing_prs = None;
        let mut empty = full.clone();
        empty.completed = vec![];
        empty.merged = Some(vec![]);
        empty.carried_over = vec![];
        empty.today = vec![];
        empty.waiting_count = Some(0);
        empty.failing_prs = Some(vec![]);
        for b in [full, no_github, no_waiting, no_failing, empty] {
            assert_eq!(as_markdown(&b), briefing_markdown(&b));
        }
    }
}
