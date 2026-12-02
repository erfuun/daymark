//! The GitHub board: **Waiting on you**, **Your PRs** and **Deploys**, with a header that says
//! how old the data is and a Refresh button. While GitHub is not connected the setup screen
//! (`gh_setup`) shows instead.
//!
//! The snapshot on screen lives in [`BoardModel`], shared by this view, the sidebar badge and
//! the tray tooltip, so all three always count the same board. Refreshes go through the model
//! (the poll loop's and the Refresh button's alike); one that is already running is shared,
//! never repeated. A failed refresh keeps the rows on screen: the engine hands back the cache.

use std::sync::Arc;
use std::time::Duration;

use daymark_core::github::{
    CiState, DeployStatus, ItemKind, PullRequest, RepoRef, ReviewState, RunConclusion, RunStatus,
    WaitReason, WorkItem, WorkflowRun,
};
use daymark_core::BoardSnapshot;
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, Hsla, SharedString, Stateful,
    Subscription, Task, Window,
};
use gpui_component::button::Button;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit_assets::IconName;
use jiff::Timestamp;
use tokio::sync::oneshot;

use super::gh_setup::GhSetup;
use super::primitives::{
    callout_banner, empty_state, section_header, status_dot, status_pill, view_header,
};
use super::{is_web_link, palette, UiDeps, UiPalette};
use crate::engine::Engine;
use crate::runtime::Rt;

/// How often the view re-renders on its own: "Updated N min ago" moves on, and Refresh comes
/// back once a rate limit has passed.
const TICK_EVERY: Duration = Duration::from_secs(30);

/// What a refresh hands back: the snapshot now on screen, or why the store failed.
pub type RefreshResult = Result<BoardSnapshot, String>;

/// The board snapshot on screen, and the refresh that may be running.
pub struct BoardModel {
    engine: Arc<Engine>,
    rt: Rt,
    snapshot: Option<BoardSnapshot>,
    refreshing: bool,
    /// Startup token discovery has not answered yet.
    connecting: bool,
    /// Why the last refresh failed (the store, not GitHub: GitHub errors are per section).
    error: Option<String>,
    /// Everyone waiting on the running refresh.
    waiters: Vec<oneshot::Sender<RefreshResult>>,
    /// Everyone waiting on a refresh that starts once the running one ends.
    queued: Vec<oneshot::Sender<RefreshResult>>,
}

impl BoardModel {
    /// Creates the model and starts loading the cached board, so it shows before the first
    /// refresh.
    pub fn new(engine: Arc<Engine>, rt: Rt, cx: &mut Context<Self>) -> BoardModel {
        let load = {
            let engine = engine.clone();
            rt.run(async move { engine.cached_board() })
        };
        cx.spawn(async move |this, cx| {
            let cached = match load.await {
                Ok(Ok(cached)) => cached,
                Ok(Err(e)) => {
                    tracing::warn!("could not read the cached board: {e}");
                    None
                }
                Err(e) => {
                    tracing::error!("cached board: {e}");
                    None
                }
            };
            let _ = this.update(cx, |m, cx| {
                // A refresh that finished first is newer than the cache.
                if m.snapshot.is_none() && cached.is_some() {
                    m.snapshot = cached;
                    cx.notify();
                }
            });
        })
        .detach();
        BoardModel {
            engine,
            rt,
            snapshot: None,
            refreshing: false,
            connecting: false,
            error: None,
            waiters: Vec::new(),
            queued: Vec::new(),
        }
    }

    /// The snapshot on screen: the latest refresh, or the cache until the first one.
    pub fn snapshot(&self) -> Option<&BoardSnapshot> {
        self.snapshot.as_ref()
    }

    /// Whether a refresh is running.
    pub fn refreshing(&self) -> bool {
        self.refreshing
    }

    /// Whether startup is still asking `gh` for a token. Refresh waits for it.
    pub fn connecting(&self) -> bool {
        self.connecting
    }

    /// Marks startup token discovery as running (`true`) or answered, either way (`false`).
    pub fn set_connecting(&mut self, connecting: bool, cx: &mut Context<Self>) {
        if self.connecting != connecting {
            self.connecting = connecting;
            cx.notify();
        }
    }

    /// Refreshes the board on the runtime and shows the result. Joins the refresh already
    /// running, if any. The receiver gets the snapshot now on screen.
    pub fn refresh(&mut self, cx: &mut Context<Self>) -> oneshot::Receiver<RefreshResult> {
        let (tx, rx) = oneshot::channel();
        self.waiters.push(tx);
        if !self.refreshing {
            self.start(cx);
        }
        rx
    }

    /// Like [`BoardModel::refresh`], but never joins a refresh already running: that one may
    /// have read settings that have since changed (a new watched repo), so a new refresh runs
    /// once it ends. Several such requests share that one queued refresh.
    pub fn refresh_after_current(
        &mut self,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<RefreshResult> {
        if !self.refreshing {
            return self.refresh(cx);
        }
        let (tx, rx) = oneshot::channel();
        self.queued.push(tx);
        rx
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.refreshing = true;
        cx.notify();
        let engine = self.engine.clone();
        let job = self.rt.run(async move { engine.refresh_board().await });
        cx.spawn(async move |this, cx| {
            let result = match job.await {
                Ok(Ok(snapshot)) => Ok(snapshot),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update(cx, |m, cx| m.finish(result, cx));
        })
        .detach();
    }

    fn finish(&mut self, result: RefreshResult, cx: &mut Context<Self>) {
        self.refreshing = false;
        match &result {
            Ok(snapshot) => {
                // Counts only: titles, repos and logins never go to the log.
                let count = |r: Result<usize, &String>| match r {
                    Ok(n) => n.to_string(),
                    Err(_) => "failed".to_string(),
                };
                tracing::info!(
                    "board shown: {} waiting, {} own PRs, {} deploy workflows",
                    count(snapshot.waiting.as_ref().map(Vec::len)),
                    count(snapshot.my_prs.as_ref().map(Vec::len)),
                    snapshot.deploys.len()
                );
                self.snapshot = Some(snapshot.clone());
                self.error = None;
            }
            Err(e) => {
                tracing::warn!("board refresh failed: {e}");
                self.error = Some(e.clone());
            }
        }
        for waiter in self.waiters.drain(..) {
            let _ = waiter.send(result.clone());
        }
        if !self.queued.is_empty() {
            self.waiters = std::mem::take(&mut self.queued);
            self.start(cx);
        }
        cx.notify();
    }
}

/// The badge and tooltip counts of a snapshot. A failed section counts as 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counts {
    /// Items waiting on the user.
    waiting: usize,
    /// The user's own open PRs whose CI is failing.
    failing: usize,
}

fn counts(snapshot: &BoardSnapshot) -> Counts {
    Counts {
        waiting: snapshot.waiting.as_ref().map_or(0, Vec::len),
        failing: snapshot.my_prs.as_ref().map_or(0, |prs| {
            prs.iter().filter(|p| p.ci == CiState::Failing).count()
        }),
    }
}

/// The tray tooltip for the board on screen. `connected` is false while the setup screen shows
/// instead of the board: the counts are unknown then, so the tooltip says so instead of
/// showing 0.
pub fn tray_tooltip(connected: bool, snapshot: Option<&BoardSnapshot>) -> String {
    match (connected, snapshot) {
        (false, _) => "Daymark — GitHub not connected".to_string(),
        (true, None) => "Daymark".to_string(),
        (true, Some(snapshot)) => {
            let Counts { waiting, failing } = counts(snapshot);
            format!("Daymark — {waiting} waiting · {failing} failing")
        }
    }
}

/// The number on the sidebar's Board entry: items waiting on the user, when there are any and
/// the board (not the setup screen) is what Board shows.
pub fn board_badge(connected: bool, snapshot: Option<&BoardSnapshot>) -> Option<usize> {
    let waiting = counts(snapshot.filter(|_| connected)?).waiting;
    (waiting > 0).then_some(waiting)
}

/// "just now", "3 min ago", "2 h ago" or "4 d ago".
fn ago(then: Timestamp, now: Timestamp) -> String {
    let secs = now.duration_since(then).as_secs().max(0);
    match secs {
        0..60 => "just now".to_string(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86400 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86400),
    }
}

/// How a chip is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Good,
    Bad,
    Busy,
    Plain,
}

fn tone_dot_color(tone: Tone, p: &UiPalette) -> Hsla {
    match tone {
        Tone::Good => p.success,
        Tone::Bad => p.danger,
        Tone::Busy => p.warning,
        Tone::Plain => p.muted,
    }
}

fn chip(text: impl Into<SharedString>, tone: Tone, cx: &App) -> gpui::Div {
    let p = palette(cx);
    status_pill(text, tone_dot_color(tone, &p), cx).flex_shrink_0()
}

fn ci_chip(ci: CiState) -> (&'static str, Tone) {
    match ci {
        CiState::Passing => ("✓", Tone::Good),
        CiState::Failing => ("✗", Tone::Bad),
        CiState::Running => ("Running", Tone::Busy),
        CiState::None => ("–", Tone::Plain),
    }
}

fn review_chip(review: ReviewState) -> Option<(&'static str, Tone)> {
    match review {
        ReviewState::Approved => Some(("Approved", Tone::Good)),
        ReviewState::ChangesRequested => Some(("Changes requested", Tone::Bad)),
        ReviewState::Pending => Some(("Review pending", Tone::Plain)),
        ReviewState::None => None,
    }
}

fn run_chip(run: &WorkflowRun) -> (String, Tone) {
    let (text, tone) = match (run.status, &run.conclusion) {
        (RunStatus::Queued, _) => ("Queued", Tone::Plain),
        (RunStatus::InProgress, _) => ("Running", Tone::Busy),
        (RunStatus::Completed, Some(RunConclusion::Success)) => ("✓", Tone::Good),
        (RunStatus::Completed, Some(RunConclusion::Failure)) => ("✗", Tone::Bad),
        (RunStatus::Completed, Some(RunConclusion::Cancelled)) => ("Cancelled", Tone::Plain),
        (RunStatus::Completed, Some(RunConclusion::Skipped)) => ("Skipped", Tone::Plain),
        (RunStatus::Completed, Some(RunConclusion::Other(other))) => {
            return (other.clone(), Tone::Plain)
        }
        (RunStatus::Completed, None) => ("–", Tone::Plain),
    };
    (text.to_string(), tone)
}

/// The small mark for an earlier run in a deploy row's history.
fn run_dot(run: &WorkflowRun) -> (&'static str, Tone) {
    match (run.status, &run.conclusion) {
        (RunStatus::Queued | RunStatus::InProgress, _) => ("●", Tone::Busy),
        (RunStatus::Completed, Some(RunConclusion::Success)) => ("✓", Tone::Good),
        (RunStatus::Completed, Some(RunConclusion::Failure)) => ("✗", Tone::Bad),
        (RunStatus::Completed, _) => ("–", Tone::Plain),
    }
}

/// How many earlier runs a deploy row shows as dots, after the latest.
const HISTORY_DOTS: usize = 4;

/// What Deploys shows under its title: notes, then (if `rows`) one row per watched workflow.
struct DeployPlan {
    notes: Vec<String>,
    rows: bool,
}

/// The header line and whether Refresh can be used.
struct Header {
    updated: String,
    /// "Rate limited — next refresh HH:MM" while the limit is still in force.
    limited: Option<String>,
    refreshing: bool,
    /// Startup is still asking `gh` for a token.
    connecting: bool,
}

impl Header {
    fn can_refresh(&self) -> bool {
        !self.refreshing && !self.connecting && self.limited.is_none()
    }
}

/// Shown in the header until startup token discovery answers.
const CONNECTING: &str = "Connecting to GitHub…";

/// A board section, for tests.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardSection {
    /// Waiting on you.
    Waiting,
    /// Your PRs.
    MyPrs,
}

/// The Board section of the main window.
pub struct BoardView {
    deps: UiDeps,
    setup: Entity<GhSetup>,
    /// Why the last click opened nothing.
    note: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
    _ticker: Task<()>,
}

impl BoardView {
    /// Creates the view. The board itself comes from the shared model in `deps`.
    pub fn new(deps: UiDeps, _: &mut Window, cx: &mut Context<Self>) -> BoardView {
        let setup = {
            let deps = deps.clone();
            cx.new(|cx| GhSetup::new(deps, cx))
        };
        let board = cx.observe(&deps.board, |_, _, cx| cx.notify());
        let problems = cx.observe(&deps.problems, |_, _, cx| cx.notify());
        // GPUI's timer, not tokio's: the view's clock-driven text must not need the runtime.
        let ticker = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK_EVERY).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        BoardView {
            deps,
            setup,
            note: None,
            _subscriptions: vec![board, problems],
            _ticker: ticker,
        }
    }

    /// Refreshes now, unless a refresh is running, startup is still connecting, or GitHub
    /// asked us to wait.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.header(cx).can_refresh() {
            return;
        }
        self.note = None;
        self.deps.board.update(cx, |m, cx| drop(m.refresh(cx)));
    }

    fn showing_setup_screen(&self, cx: &App) -> bool {
        self.deps.problems.read(cx).github.is_some()
    }

    fn header(&self, cx: &App) -> Header {
        let model = self.deps.board.read(cx);
        let now = self.deps.clock.now();
        let snapshot = model.snapshot();
        let updated = match snapshot {
            Some(s) => format!("Updated {}", ago(s.fetched_at, now.timestamp())),
            None if model.refreshing() => "Loading...".to_string(),
            None => "Not updated yet".to_string(),
        };
        // A reset time already past (an all-failed refresh keeps the old one) is no limit.
        let limited = snapshot
            .and_then(|s| s.rate_limited_until)
            .filter(|until| *until > now.timestamp())
            .map(|until| {
                let at = until
                    .to_zoned_datetime(now.time_zone().clone())
                    .strftime("%H:%M");
                format!("Rate limited — next refresh {at}")
            });
        Header {
            updated,
            limited,
            refreshing: model.refreshing(),
            connecting: model.connecting(),
        }
    }

    /// Opens `url` in the browser. Only web links are handed to the shell, even from GitHub.
    fn open(&mut self, url: &str, cx: &mut Context<Self>) {
        if is_web_link(url) {
            self.note = None;
            cx.open_url(url);
        } else {
            tracing::warn!("not opening a board link that is not a web link");
            self.note = Some(format!("Not opened: {url} is not a web link").into());
        }
        cx.notify();
    }

    /// What Deploys shows, from the watched list in effect and the snapshot.
    fn deploy_plan(&self, snapshot: &BoardSnapshot) -> DeployPlan {
        let watched = self
            .deps
            .settings
            .read()
            .map(|s| s.watched.clone())
            .unwrap_or_default();
        if watched.is_empty() {
            return DeployPlan {
                notes: vec!["Add repos to watch in Settings".to_string()],
                rows: false,
            };
        }
        // The engine skips these, so they would never get runs.
        let mut notes: Vec<String> = watched
            .iter()
            .filter(|w| RepoRef::parse(&w.repo).is_none())
            .map(|w| format!("Invalid repo '{}' in Settings", w.repo))
            .collect();
        // The engine fetches runs per workflow file, so a repo alone shows nothing.
        let fetched = watched
            .iter()
            .any(|w| RepoRef::parse(&w.repo).is_some() && !w.workflows.is_empty());
        if !fetched {
            if notes.is_empty() {
                notes.push(
                    "Add the workflow files to watch in Settings (for example owner/name: deploy.yml)"
                        .to_string(),
                );
            }
            return DeployPlan { notes, rows: false };
        }
        if snapshot.deploys.is_empty() {
            notes.push("No deploy runs yet. They load on the next refresh.".to_string());
            return DeployPlan { notes, rows: false };
        }
        DeployPlan { notes, rows: true }
    }

    /// One clickable row: `owner/name#1`, the title, chips and the time.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        selector: String,
        reference: String,
        title: String,
        chips: Vec<AnyElement>,
        when: String,
        url: String,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let p = palette(cx);
        let mono = cx.theme().mono_font_family.clone();
        h_flex()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .w_full()
            .min_h(px(34.))
            .items_center()
            .gap_2p5()
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .child(
                div()
                    .flex_none()
                    .font_family(mono)
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(reference),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.5))
                    .text_color(p.text)
                    .child(title),
            )
            .children(chips)
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(when),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open(&url, cx)))
    }

    fn waiting_row(
        &self,
        i: usize,
        item: &WorkItem,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let mut chips = vec![div()
            .flex_none()
            .text_size(px(12.))
            .text_color(p.muted)
            .child(format!("@{}", item.author))
            .into_any_element()];
        if item.kind == ItemKind::Issue {
            chips.push(chip("Issue", Tone::Plain, cx).into_any_element());
        }
        if item.reason == WaitReason::Assigned {
            chips.push(chip("Assigned", Tone::Plain, cx).into_any_element());
        }
        self.row(
            format!("waiting-{i}"),
            format!("{}#{}", item.repo, item.number),
            item.title.clone(),
            chips,
            ago(item.updated_at, now),
            item.url.clone(),
            cx,
        )
        .into_any_element()
    }

    fn pr_row(
        &self,
        i: usize,
        pr: &PullRequest,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (ci, tone) = ci_chip(pr.ci);
        let mut chips = vec![chip(ci, tone, cx).into_any_element()];
        if let Some((review, tone)) = review_chip(pr.review) {
            chips.push(chip(review, tone, cx).into_any_element());
        }
        if pr.draft {
            chips.push(chip("Draft", Tone::Plain, cx).into_any_element());
        }
        if pr.mergeable == Some(false) {
            chips.push(chip("Conflicts", Tone::Busy, cx).into_any_element());
        }
        self.row(
            format!("pr-{i}"),
            format!("{}#{}", pr.repo, pr.number),
            pr.title.clone(),
            chips,
            ago(pr.updated_at, now),
            pr.url.clone(),
            cx,
        )
        .into_any_element()
    }

    fn deploy_row(
        &self,
        i: usize,
        deploy: &DeployStatus,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let mono = cx.theme().mono_font_family.clone();
        let label = format!("{} · {}", deploy.repo, deploy.workflow);
        match &deploy.runs {
            Err(e) => callout_banner(format!("{label}: {e}"), p.danger, cx)
                .debug_selector(move || format!("deploy-error-{i}"))
                .into_any_element(),
            Ok(runs) => match runs.first() {
                None => div()
                    .px_2p5()
                    .py_1p5()
                    .text_size(px(12.5))
                    .text_color(p.muted)
                    .child(format!("{label}: no runs yet"))
                    .into_any_element(),
                Some(run) => {
                    let (text, tone) = run_chip(run);
                    // The runs come newest first: the row is the latest, the dots the ones before.
                    let history = h_flex()
                        .debug_selector(move || format!("deploy-{i}-history"))
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .children(runs.iter().skip(1).take(HISTORY_DOTS).enumerate().map(
                            |(j, r)| {
                                let (_, tone) = run_dot(r);
                                status_dot(tone_dot_color(tone, &p))
                                    .debug_selector(move || format!("deploy-{i}-dot-{j}"))
                            },
                        ));
                    let branch_pill = div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.))
                        .rounded_sm()
                        .bg(p.hover)
                        .font_family(mono)
                        .text_size(px(11.5))
                        .text_color(p.muted)
                        .child(run.branch.clone())
                        .into_any_element();
                    let chips = vec![
                        chip(text, tone, cx).into_any_element(),
                        history.into_any_element(),
                        branch_pill,
                    ];
                    self.row(
                        format!("deploy-{i}"),
                        label,
                        run.workflow.clone(),
                        chips,
                        ago(run.created_at, now),
                        run.url.clone(),
                        cx,
                    )
                    .into_any_element()
                }
            },
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let header = self.header(cx);
        let can_refresh = header.can_refresh();
        let right = h_flex()
            .items_center()
            .gap_2()
            .when(header.connecting, |row| {
                row.child(
                    h_flex()
                        .debug_selector(|| "board-connecting".into())
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .bg(p.hover)
                        .child(status_dot(p.muted))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(CONNECTING),
                        ),
                )
            })
            .children(header.limited.map(|l| {
                status_pill(l, p.warning, cx)
                    .border_color(p.warning.alpha(0.35))
                    .bg(p.warning.alpha(0.10))
            }))
            .child(
                div().debug_selector(|| "board-refresh".into()).child(
                    Button::new("board-refresh")
                        .outline()
                        .small()
                        .icon(Icon::new(IconName::RefreshCw).size(px(13.)))
                        .label("Refresh")
                        .loading(header.refreshing)
                        .disabled(!can_refresh)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                ),
            )
            .into_any_element();

        view_header("Board", header.updated, Some(right), cx)
            .debug_selector(|| "board-header".into())
    }

    fn render_board(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let model = self.deps.board.read(cx);
        let store_error = model.error.clone();
        let snapshot = model.snapshot().cloned();
        let now = self.deps.clock.now().timestamp();

        let mut body = v_flex().gap_5();
        match &snapshot {
            None => {
                body = body.child(
                    empty_state(
                        IconName::GitPullRequest,
                        "No board data yet",
                        Some("The board loads on the first refresh.".into()),
                        cx,
                    )
                    .debug_selector(|| "board-empty".into()),
                );
            }
            Some(snapshot) => {
                let waiting = match &snapshot.waiting {
                    Err(e) => vec![callout_banner(e.clone(), p.danger, cx)
                        .debug_selector(|| "waiting-error".into())
                        .into_any_element()],
                    Ok(items) if items.is_empty() => vec![empty_state(
                        IconName::GitPullRequest,
                        "Nothing waiting on you.",
                        None,
                        cx,
                    )
                    .debug_selector(|| "waiting-empty".into())
                    .into_any_element()],
                    Ok(items) => items
                        .iter()
                        .enumerate()
                        .map(|(i, item)| self.waiting_row(i, item, now, cx))
                        .collect(),
                };
                let mine = match &snapshot.my_prs {
                    Err(e) => vec![callout_banner(e.clone(), p.danger, cx)
                        .debug_selector(|| "my-prs-error".into())
                        .into_any_element()],
                    Ok(prs) if prs.is_empty() => {
                        vec![
                            empty_state(IconName::GitPullRequest, "No open PRs.", None, cx)
                                .debug_selector(|| "my-prs-empty".into())
                                .into_any_element(),
                        ]
                    }
                    Ok(prs) => prs
                        .iter()
                        .enumerate()
                        .map(|(i, pr)| self.pr_row(i, pr, now, cx))
                        .collect(),
                };
                let plan = self.deploy_plan(snapshot);
                let mut deploys: Vec<AnyElement> = plan
                    .notes
                    .into_iter()
                    .enumerate()
                    .map(|(i, text)| {
                        div()
                            .debug_selector(move || format!("deploys-note-{i}"))
                            .px_2p5()
                            .py_1p5()
                            .text_size(px(12.5))
                            .text_color(p.muted)
                            .child(text)
                            .into_any_element()
                    })
                    .collect();
                if plan.rows {
                    deploys.extend(
                        snapshot
                            .deploys
                            .iter()
                            .enumerate()
                            .map(|(i, d)| self.deploy_row(i, d, now, cx)),
                    );
                }
                let waiting_count = snapshot.waiting.as_ref().ok().map(Vec::len);
                let mine_count = snapshot.my_prs.as_ref().ok().map(Vec::len);
                body = body
                    .child(section("Waiting on you", waiting_count, waiting, cx))
                    .child(section("Your PRs", mine_count, mine, cx))
                    .child(section("Deploys", None, deploys, cx));
            }
        }

        v_flex()
            .gap_3()
            .child(self.render_header(cx))
            .children(store_error.map(|e| {
                callout_banner(format!("Could not refresh the board: {e}"), p.danger, cx)
                    .debug_selector(|| "board-store-error".into())
            }))
            .children(self.note.clone().map(|n| callout_banner(n, p.danger, cx)))
            .child(body)
    }
}

/// A titled section with an optional count.
fn section(
    title: &'static str,
    count: Option<usize>,
    rows: Vec<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_1p5()
        .child(section_header(title, count, cx))
        .child(v_flex().gap_0p5().children(rows))
}

impl Render for BoardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if self.showing_setup_screen(cx) {
            self.setup.clone().into_any_element()
        } else {
            v_flex()
                .max_w(px(900.))
                .p_6()
                .child(self.render_board(cx))
                .into_any_element()
        };
        div()
            .id("board-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(content)
    }
}

// Test-only views of what is on screen.
#[cfg(test)]
impl BoardView {
    pub fn showing_setup(&self, cx: &App) -> bool {
        self.showing_setup_screen(cx)
    }

    pub fn setup_message(&self, cx: &App) -> String {
        self.setup.read(cx).message(cx)
    }

    /// Rows in Waiting on you, Your PRs and Deploys.
    pub fn row_counts(&self, cx: &App) -> (usize, usize, usize) {
        let Some(s) = self.deps.board.read(cx).snapshot() else {
            return (0, 0, 0);
        };
        let deploys = if !self.deploy_plan(s).rows {
            0
        } else {
            s.deploys
                .iter()
                .filter(|d| d.runs.as_ref().is_ok_and(|r| !r.is_empty()))
                .count()
        };
        (
            s.waiting.as_ref().map_or(0, Vec::len),
            s.my_prs.as_ref().map_or(0, Vec::len),
            deploys,
        )
    }

    /// The CI chip of each of Your PRs.
    pub fn ci_chips(&self, cx: &App) -> Vec<&'static str> {
        self.deps
            .board
            .read(cx)
            .snapshot()
            .and_then(|s| s.my_prs.as_ref().ok())
            .map(|prs| prs.iter().map(|p| ci_chip(p.ci).0).collect())
            .unwrap_or_default()
    }

    pub fn section_error(&self, section: BoardSection, cx: &App) -> Option<String> {
        let s = self.deps.board.read(cx).snapshot()?;
        match section {
            BoardSection::Waiting => s.waiting.as_ref().err().cloned(),
            BoardSection::MyPrs => s.my_prs.as_ref().err().cloned(),
        }
    }

    pub fn deploys_notes(&self, cx: &App) -> Vec<String> {
        self.deps
            .board
            .read(cx)
            .snapshot()
            .map(|s| self.deploy_plan(s).notes)
            .unwrap_or_default()
    }

    /// The history dots of deploy row `i`, oldest last.
    pub fn deploy_history(&self, i: usize, cx: &App) -> Vec<&'static str> {
        self.deps
            .board
            .read(cx)
            .snapshot()
            .and_then(|s| s.deploys.get(i))
            .and_then(|d| d.runs.as_ref().ok())
            .map(|runs| {
                runs.iter()
                    .skip(1)
                    .take(HISTORY_DOTS)
                    .map(|r| run_dot(r).0)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn header_text(&self, cx: &App) -> String {
        let h = self.header(cx);
        let mut text = h.updated;
        if h.connecting {
            text = format!("{text} · {CONNECTING}");
        }
        if let Some(l) = h.limited {
            text = format!("{text} · {l}");
        }
        text
    }

    pub fn refresh_enabled(&self, cx: &App) -> bool {
        self.header(cx).can_refresh()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use daymark_core::github::{
        CiState, ItemKind, PullRequest, RepoRef, ReviewState, RunConclusion, RunStatus, WaitReason,
        WorkItem, WorkflowRun,
    };
    use daymark_core::{BoardSnapshot, Clock, WatchedRepo};
    use daymark_github::{GhError, GitHubClient, GitHubSource};
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
    use jiff::{SignedDuration, ToSpan};

    use super::*;
    use crate::ui::test_support::{
        center, draw, open, setup, setup_with_github, FakeRunner, Setup,
    };

    /// Never contacted: the fake runner's token only feeds the client builder.
    const NOWHERE: &str = "http://127.0.0.1:9";

    fn item(n: u64) -> WorkItem {
        WorkItem {
            kind: ItemKind::PullRequest,
            reason: WaitReason::ReviewRequested,
            repo: RepoRef::parse("owner/name").unwrap(),
            number: n,
            title: format!("Waiting {n}"),
            url: format!("https://github.com/owner/name/pull/{n}"),
            author: "someone".into(),
            updated_at: "2026-03-02T05:00:00Z".parse().unwrap(),
        }
    }

    fn pr(n: u64, ci: CiState) -> PullRequest {
        PullRequest {
            repo: RepoRef::parse("owner/name").unwrap(),
            number: n,
            title: format!("Mine {n}"),
            url: format!("https://github.com/owner/name/pull/{n}"),
            draft: false,
            ci,
            review: ReviewState::Pending,
            mergeable: Some(true),
            updated_at: "2026-03-02T05:00:00Z".parse().unwrap(),
        }
    }

    fn run() -> WorkflowRun {
        WorkflowRun {
            id: 7,
            workflow: "deploy".into(),
            branch: "main".into(),
            status: RunStatus::Completed,
            conclusion: Some(RunConclusion::Success),
            created_at: "2026-03-02T05:00:00Z".parse().unwrap(),
            url: "https://github.com/owner/name/actions/runs/7".into(),
        }
    }

    fn watch_one(s: &Setup) {
        s.deps.settings.write().unwrap().watched = vec![WatchedRepo {
            repo: "owner/name".into(),
            workflows: vec!["deploy.yml".into()],
            branch: Some("main".into()),
        }];
    }

    fn open_board<'a>(
        cx: &'a mut TestAppContext,
        s: &Setup,
    ) -> (Entity<BoardView>, &'a mut VisualTestContext) {
        let deps = s.deps.clone();
        let (view, vcx) = open(cx, move |window, cx| BoardView::new(deps, window, cx));
        vcx.run_until_parked();
        (view, vcx)
    }

    /// What the poll loop does: refresh through the shared model, then let it finish.
    fn refresh(s: &Setup, cx: &mut VisualTestContext) {
        s.deps.board.update(cx, |m, cx| drop(m.refresh(cx)));
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn renders_sections_from_snapshot(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        s.gh.set_waiting_on_me(Ok(vec![item(1), item(2)]));
        s.gh.set_my_open_prs(Ok(vec![pr(3, CiState::Failing)]));
        s.gh.set_workflow_runs(Ok(vec![run()]));
        watch_one(&s);
        let (view, cx) = open_board(cx, &s);
        refresh(&s, cx);

        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (2, 1, 1));
        assert_eq!(view.read_with(cx, |v, cx| v.ci_chips(cx)), ["✗"]);
        assert!(view.read_with(cx, |v, cx| v.deploys_notes(cx)).is_empty());
        draw(cx);
        for selector in ["board-header", "waiting-0", "waiting-1", "pr-0", "deploy-0"] {
            assert!(cx.debug_bounds(selector).is_some(), "{selector}");
        }

        // Clicking a row opens its page.
        let at = center(cx, "waiting-1");
        cx.simulate_click(at, Modifiers::none());
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://github.com/owner/name/pull/2")
        );
    }

    #[gpui::test]
    async fn non_web_urls_are_not_opened(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        let mut odd = item(1);
        odd.url = "file:///C:/Windows/System32/calc.exe".into();
        s.gh.set_waiting_on_me(Ok(vec![odd]));
        let (_view, cx) = open_board(cx, &s);
        refresh(&s, cx);
        draw(cx);
        let at = center(cx, "waiting-0");
        cx.simulate_click(at, Modifiers::none());
        assert_eq!(cx.opened_url(), None);
    }

    #[gpui::test]
    async fn section_error_shown_inline(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        s.gh.set_waiting_on_me(Ok(vec![item(1), item(2)]));
        s.gh.set_my_open_prs(Err(GhError::SsoRequired { org: None }));
        let (view, cx) = open_board(cx, &s);
        refresh(&s, cx);

        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (2, 0, 0));
        let error = view
            .read_with(cx, |v, cx| v.section_error(BoardSection::MyPrs, cx))
            .expect("Your PRs shows its error");
        assert!(error.contains("SSO"), "{error}");
        assert_eq!(
            view.read_with(cx, |v, cx| v.section_error(BoardSection::Waiting, cx)),
            None
        );
        // No watched repos.
        assert_eq!(
            view.read_with(cx, |v, cx| v.deploys_notes(cx)),
            ["Add repos to watch in Settings"]
        );
        draw(cx);
        for selector in ["my-prs-error", "waiting-0", "waiting-1", "deploys-note-0"] {
            assert!(cx.debug_bounds(selector).is_some(), "{selector}");
        }
        assert!(cx.debug_bounds("pr-0").is_none());
    }

    #[gpui::test]
    async fn shows_cached_when_offline(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        s.gh.set_waiting_on_me(Ok(vec![item(1), item(2)]));
        s.gh.set_my_open_prs(Ok(vec![pr(3, CiState::Passing)]));
        // An earlier run of the app cached this board.
        s.deps.engine.refresh_board().await.unwrap();
        s.clock.advance(10.minutes());
        let offline = || GhError::Network("offline".into());
        s.gh.set_waiting_on_me(Err(offline()));
        s.gh.set_my_open_prs(Err(offline()));

        let (view, cx) = open_board(cx, &s);
        // The cache shows before any refresh.
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (2, 1, 0));
        assert!(view
            .read_with(cx, |v, cx| v.header_text(cx))
            .contains("Updated 10 min ago"));

        // While the refresh runs, the cached rows stay and Refresh is busy.
        s.deps.board.update(cx, |m, cx| drop(m.refresh(cx)));
        assert!(s.deps.board.read_with(cx, |m, _| m.refreshing()));
        assert!(!view.read_with(cx, |v, cx| v.refresh_enabled(cx)));
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (2, 1, 0));
        cx.run_until_parked();

        assert!(!s.deps.board.read_with(cx, |m, _| m.refreshing()));
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (2, 1, 0));
        assert!(view
            .read_with(cx, |v, cx| v.header_text(cx))
            .contains("Updated 10 min ago"));
        draw(cx);
        assert!(cx.debug_bounds("waiting-1").is_some());
    }

    #[gpui::test]
    async fn setup_screen_when_not_logged_in(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        s.deps
            .problems
            .update(cx, |p, _| p.github = Some(GhError::NotLoggedIn));
        let (view, cx) = open_board(cx, &s);
        assert!(view.read_with(cx, |v, cx| v.showing_setup(cx)));
        let text = view.read_with(cx, |v, cx| v.setup_message(cx));
        assert!(text.contains("gh auth login"), "{text}");
        draw(cx);
        assert!(cx.debug_bounds("gh-setup").is_some());
        assert!(cx.debug_bounds("gh-try-again").is_some());
        assert!(cx.debug_bounds("board-header").is_none());

        // A missing gh says how to install it.
        s.deps
            .problems
            .update(cx, |p, _| p.github = Some(GhError::GhMissing));
        let text = view.read_with(cx, |v, cx| v.setup_message(cx));
        assert!(text.contains("winget install GitHub.cli"), "{text}");
    }

    #[gpui::test]
    async fn try_again_switches_to_board(cx: &mut TestAppContext) {
        // Building the octocrab client spawns onto tokio.
        let tokio_rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let _tokio = tokio_rt.enter();

        let mut s = setup(cx, None);
        s.gh.set_waiting_on_me(Ok(vec![item(1)]));
        // Startup: not signed in. First Try again: gh missing. Second: a token.
        let runner = FakeRunner::seq(vec![
            Ok((1, String::new())),
            Err(std::io::ErrorKind::NotFound),
            Ok((0, "test-token\n".into())),
        ]);
        let startup = GitHubClient::new(runner.clone(), Some(NOWHERE.into())).unwrap_err();
        assert_eq!(startup, GhError::NotLoggedIn);
        s.deps.problems.update(cx, |p, _| p.github = Some(startup));
        let (fake, r) = (s.gh.clone(), runner.clone());
        s.deps.connect_gh = Arc::new(move || {
            GitHubClient::new(r.clone(), Some(NOWHERE.into()))?;
            // The client proved the login; the board reads the fake.
            Ok(fake.clone() as Arc<dyn GitHubSource>)
        });
        let (view, cx) = open_board(cx, &s);
        assert!(view.read_with(cx, |v, cx| v.showing_setup(cx)));

        draw(cx);
        let at = center(cx, "gh-try-again");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(runner.calls(), 2);
        assert!(view.read_with(cx, |v, cx| v.showing_setup(cx)));
        assert_eq!(
            s.deps.problems.read_with(cx, |p, _| p.github.clone()),
            Some(GhError::GhMissing),
            "the newer error replaces the old one"
        );

        draw(cx);
        let at = center(cx, "gh-try-again");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(runner.calls(), 3);
        assert!(!view.read_with(cx, |v, cx| v.showing_setup(cx)));
        assert_eq!(s.deps.problems.read_with(cx, |p, _| p.github.clone()), None);
        assert!(s.deps.engine.github().is_some());
        // Connecting refreshed the board.
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (1, 0, 0));
        draw(cx);
        assert!(cx.debug_bounds("board-header").is_some());
        assert!(cx.debug_bounds("waiting-0").is_some());
    }

    #[gpui::test]
    async fn rate_limited_until_later_disables_refresh(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        // 09:00 Tehran; GitHub says the limit resets at 09:10.
        let reset = s.clock.now().timestamp() + SignedDuration::from_mins(10);
        s.gh.set_waiting_on_me(Err(GhError::RateLimited {
            reset_at: Some(reset),
        }));
        let (view, cx) = open_board(cx, &s);
        refresh(&s, cx);
        let header = view.read_with(cx, |v, cx| v.header_text(cx));
        assert!(
            header.contains("Rate limited — next refresh 09:10"),
            "{header}"
        );
        assert!(!view.read_with(cx, |v, cx| v.refresh_enabled(cx)));
        // Clicking Refresh while limited makes no GitHub call.
        let calls = s.gh.waiting_on_me_calls();
        click_refresh(cx);
        assert_eq!(s.gh.waiting_on_me_calls(), calls);

        // Once the reset time passes, the next tick re-renders with Refresh enabled.
        let renders = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = renders.clone();
        let _watch =
            cx.update(|_, cx| cx.observe(&view, move |_, _| counted.set(counted.get() + 1)));
        s.clock.advance(11.minutes());
        cx.executor().advance_clock(Duration::from_secs(60));
        cx.run_until_parked();
        assert!(renders.get() >= 1, "the view's own tick re-rendered it");
        assert!(view.read_with(cx, |v, cx| v.refresh_enabled(cx)));
        assert!(!view
            .read_with(cx, |v, cx| v.header_text(cx))
            .contains("Rate limited"));
        click_refresh(cx);
        assert_eq!(s.gh.waiting_on_me_calls(), calls + 1);
    }

    /// Clicks the drawn Refresh button.
    fn click_refresh(cx: &mut VisualTestContext) {
        draw(cx);
        let at = center(cx, "board-refresh");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn rate_limit_from_a_manual_refresh_holds_the_poll_loop(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        s.gh.set_waiting_on_me(Ok(vec![item(1)]));
        let (view, cx) = open_board(cx, &s);
        refresh(&s, cx);
        let reset = s.clock.now().timestamp() + SignedDuration::from_mins(10);
        s.gh.set_waiting_on_me(Err(GhError::RateLimited {
            reset_at: Some(reset),
        }));
        let calls = s.gh.waiting_on_me_calls();
        click_refresh(cx);
        assert_eq!(
            s.gh.waiting_on_me_calls(),
            calls + 1,
            "the click asked GitHub"
        );
        assert!(view
            .read_with(cx, |v, cx| v.header_text(cx))
            .contains("Rate limited — next refresh 09:10"));

        // One poll interval later the loop's refresh comes, still inside the limit: the
        // engine makes no call and the board stays as it was.
        s.gh.set_waiting_on_me(Ok(vec![]));
        s.clock.advance(3.minutes());
        cx.executor().advance_clock(Duration::from_secs(180));
        refresh(&s, cx);
        assert_eq!(s.gh.waiting_on_me_calls(), calls + 1);
        assert_eq!(
            s.gh.my_open_prs_calls(),
            2,
            "one per refresh that reached GitHub"
        );
        // Still the limited board from the click, not a new fetch.
        let waiting = view.read_with(cx, |v, cx| v.section_error(BoardSection::Waiting, cx));
        assert!(waiting.is_some_and(|e| e.contains("rate limit")));
        assert!(!view.read_with(cx, |v, cx| v.refresh_enabled(cx)));
    }

    #[gpui::test]
    async fn refresh_waits_while_connecting(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        s.gh.set_waiting_on_me(Ok(vec![item(1)]));
        // What startup does until `gh` answers.
        s.deps.board.update(cx, |m, cx| m.set_connecting(true, cx));
        let (view, cx) = open_board(cx, &s);
        let header = view.read_with(cx, |v, cx| v.header_text(cx));
        assert!(header.contains("Connecting to GitHub…"), "{header}");
        assert!(!view.read_with(cx, |v, cx| v.refresh_enabled(cx)));
        draw(cx);
        assert!(cx.debug_bounds("board-connecting").is_some());
        click_refresh(cx);
        assert_eq!(s.gh.waiting_on_me_calls(), 0, "nothing while connecting");

        s.deps.board.update(cx, |m, cx| m.set_connecting(false, cx));
        assert!(view.read_with(cx, |v, cx| v.refresh_enabled(cx)));
        assert!(!view
            .read_with(cx, |v, cx| v.header_text(cx))
            .contains("Connecting"));
        click_refresh(cx);
        assert_eq!(s.gh.waiting_on_me_calls(), 1);
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (1, 0, 0));
    }

    /// A source whose `waiting_on_me` waits for the test to open the gate, so a refresh can be
    /// caught in flight.
    struct Gated {
        inner: Arc<daymark_github::FakeGitHub>,
        gate: Arc<tokio::sync::Semaphore>,
    }

    #[async_trait::async_trait]
    impl GitHubSource for Gated {
        async fn waiting_on_me(&self) -> Result<Vec<WorkItem>, GhError> {
            let _open = self.gate.acquire().await.expect("gate");
            self.inner.waiting_on_me().await
        }
        async fn my_open_prs(&self) -> Result<Vec<PullRequest>, GhError> {
            self.inner.my_open_prs().await
        }
        async fn merged_by_me_since(
            &self,
            since: jiff::Timestamp,
        ) -> Result<Vec<daymark_core::github::MergedPr>, GhError> {
            self.inner.merged_by_me_since(since).await
        }
        async fn workflow_runs(
            &self,
            repo: &RepoRef,
            workflow_file: &str,
            branch: Option<&str>,
            limit: u8,
        ) -> Result<Vec<WorkflowRun>, GhError> {
            self.inner
                .workflow_runs(repo, workflow_file, branch, limit)
                .await
        }
    }

    #[gpui::test]
    async fn settings_save_refreshes_after_the_one_in_flight(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        s.deps.engine.set_github(Some(Arc::new(Gated {
            inner: s.gh.clone(),
            gate: gate.clone(),
        })));
        s.gh.set_workflow_runs(Ok(vec![run()]));
        let (view, cx) = open_board(cx, &s);

        // A refresh starts with nothing watched and stalls on GitHub.
        s.deps.board.update(cx, |m, cx| drop(m.refresh(cx)));
        cx.run_until_parked();
        assert!(s.deps.board.read_with(cx, |m, _| m.refreshing()));
        assert_eq!(s.gh.workflow_runs_calls(), 0);

        // A settings save adds a watched repo; what the woken poll loop asks for.
        watch_one(&s);
        let mut after_save = s.deps.board.update(cx, |m, cx| m.refresh_after_current(cx));
        gate.add_permits(10);
        cx.run_until_parked();

        // The stale refresh finished, then a fresh one ran with the new watched list.
        assert_eq!(s.gh.waiting_on_me_calls(), 2);
        assert_eq!(s.gh.workflow_runs_calls(), 1);
        let seen = after_save.try_recv().expect("answered").expect("refreshed");
        assert_eq!(seen.deploys.len(), 1);
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)).2, 1);
        assert!(!s.deps.board.read_with(cx, |m, _| m.refreshing()));
        draw(cx);
        assert!(cx.debug_bounds("deploy-0").is_some());
    }

    fn run_of(id: u64, status: RunStatus, conclusion: Option<RunConclusion>) -> WorkflowRun {
        WorkflowRun {
            id,
            status,
            conclusion,
            url: format!("https://github.com/owner/name/actions/runs/{id}"),
            ..run()
        }
    }

    #[gpui::test]
    async fn deploy_row_shows_earlier_runs(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        let done = RunStatus::Completed;
        // Newest first, as GitHub lists them; five, the most the engine fetches.
        s.gh.set_workflow_runs(Ok(vec![
            run_of(5, done, Some(RunConclusion::Success)),
            run_of(4, done, Some(RunConclusion::Failure)),
            run_of(3, RunStatus::InProgress, None),
            run_of(2, done, Some(RunConclusion::Success)),
            run_of(1, done, Some(RunConclusion::Cancelled)),
        ]));
        watch_one(&s);
        let (view, cx) = open_board(cx, &s);
        refresh(&s, cx);
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)).2, 1);
        assert_eq!(
            view.read_with(cx, |v, cx| v.deploy_history(0, cx)),
            ["✗", "●", "✓", "–"]
        );
        draw(cx);
        assert!(cx.debug_bounds("deploy-0").is_some());
        assert!(cx.debug_bounds("deploy-0-history").is_some());
        // The row itself opens the latest run.
        let at = center(cx, "deploy-0");
        cx.simulate_click(at, Modifiers::none());
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://github.com/owner/name/actions/runs/5")
        );
    }

    #[gpui::test]
    async fn invalid_watched_repo_is_named(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        s.gh.set_workflow_runs(Ok(vec![run()]));
        let bad = WatchedRepo {
            repo: "not-a-repo".into(),
            workflows: vec!["deploy.yml".into()],
            branch: None,
        };
        s.deps.settings.write().unwrap().watched = vec![bad.clone()];
        let (view, cx) = open_board(cx, &s);
        refresh(&s, cx);
        // Not "No deploy runs yet" forever: the engine never fetches it.
        assert_eq!(
            view.read_with(cx, |v, cx| v.deploys_notes(cx)),
            ["Invalid repo 'not-a-repo' in Settings"]
        );
        draw(cx);
        assert!(cx.debug_bounds("deploys-note-0").is_some());

        // Next to a good one, the good one still has its row.
        watch_one(&s);
        s.deps.settings.write().unwrap().watched.push(bad);
        refresh(&s, cx);
        assert_eq!(
            view.read_with(cx, |v, cx| v.deploys_notes(cx)),
            ["Invalid repo 'not-a-repo' in Settings"]
        );
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)).2, 1);
        draw(cx);
        assert!(cx.debug_bounds("deploy-0").is_some());
    }

    #[gpui::test]
    async fn rate_limit_in_the_past_leaves_refresh_enabled(cx: &mut TestAppContext) {
        let s = setup_with_github(cx);
        s.gh.set_waiting_on_me(Ok(vec![item(1)]));
        let (view, cx) = open_board(cx, &s);
        refresh(&s, cx);
        // Limited for a minute, then everything fails for another reason five minutes later:
        // the engine returns the cache with the old (past) reset time.
        let reset = s.clock.now().timestamp() + SignedDuration::from_mins(1);
        let limited = GhError::RateLimited {
            reset_at: Some(reset),
        };
        s.gh.set_waiting_on_me(Err(limited.clone()));
        s.gh.set_my_open_prs(Err(limited));
        refresh(&s, cx);
        s.clock.advance(5.minutes());
        s.gh.set_waiting_on_me(Err(GhError::Network("x".into())));
        s.gh.set_my_open_prs(Err(GhError::Network("x".into())));
        refresh(&s, cx);
        let shown = s
            .deps
            .board
            .read_with(cx, |m, _| m.snapshot().and_then(|b| b.rate_limited_until));
        assert_eq!(shown, Some(reset), "the past reset time is still on it");

        assert!(view.read_with(cx, |v, cx| v.refresh_enabled(cx)));
        assert!(!view
            .read_with(cx, |v, cx| v.header_text(cx))
            .contains("Rate limited"));
        assert_eq!(view.read_with(cx, |v, cx| v.row_counts(cx)), (1, 0, 0));
    }

    fn snapshot(
        waiting: Result<Vec<WorkItem>, String>,
        my_prs: Result<Vec<PullRequest>, String>,
    ) -> BoardSnapshot {
        BoardSnapshot {
            waiting,
            my_prs,
            deploys: Vec::new(),
            fetched_at: "2026-03-02T05:00:00Z".parse().unwrap(),
            rate_limited_until: None,
        }
    }

    #[test]
    fn tooltip_and_badge_count_the_snapshot_shown() {
        let full = snapshot(
            Ok(vec![item(1), item(2)]),
            Ok(vec![
                pr(3, CiState::Failing),
                pr(4, CiState::Passing),
                pr(5, CiState::Failing),
                pr(6, CiState::Running),
            ]),
        );
        assert_eq!(
            tray_tooltip(true, Some(&full)),
            "Daymark — 2 waiting · 2 failing"
        );
        assert_eq!(board_badge(true, Some(&full)), Some(2));

        // Failed sections count as nothing.
        let failed = snapshot(Err("x".into()), Err("y".into()));
        assert_eq!(
            tray_tooltip(true, Some(&failed)),
            "Daymark — 0 waiting · 0 failing"
        );
        assert_eq!(board_badge(true, Some(&failed)), None);
        let half = snapshot(Err("x".into()), Ok(vec![pr(3, CiState::Failing)]));
        assert_eq!(
            tray_tooltip(true, Some(&half)),
            "Daymark — 0 waiting · 1 failing"
        );

        // No board yet.
        assert_eq!(tray_tooltip(true, None), "Daymark");
        // GitHub not connected: the counts are unknown, not 0, and a cached board is not shown.
        assert_eq!(
            tray_tooltip(false, Some(&full)),
            "Daymark — GitHub not connected"
        );
        assert_eq!(tray_tooltip(false, None), "Daymark — GitHub not connected");
        assert_eq!(board_badge(false, Some(&full)), None);
    }

    #[gpui::test]
    async fn board_renders_narrow_long_pr_title_with_status_pills_and_history_dots(
        cx: &mut TestAppContext,
    ) {
        let s = setup_with_github(cx);
        s.gh.set_waiting_on_me(Ok(vec![item(1)]));
        let mut long_pr = pr(3, CiState::Failing);
        long_pr.title = "A".repeat(160);
        long_pr.review = ReviewState::ChangesRequested;
        long_pr.mergeable = Some(false);
        s.gh.set_my_open_prs(Ok(vec![long_pr]));
        let done = RunStatus::Completed;
        s.gh.set_workflow_runs(Ok(vec![
            run_of(5, done, Some(RunConclusion::Success)),
            run_of(4, done, Some(RunConclusion::Failure)),
            run_of(3, RunStatus::InProgress, None),
            run_of(2, done, Some(RunConclusion::Success)),
            run_of(1, done, Some(RunConclusion::Cancelled)),
        ]));
        watch_one(&s);

        let deps = s.deps.clone();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        let handle = cx.open_window(gpui::size(px(760.), px(520.)), move |window, cx| {
            let view = cx.new(|cx| BoardView::new(deps, window, cx));
            *out.borrow_mut() = Some(view.clone());
            gpui_component::Root::new(view, window, cx)
        });
        let view = slot.borrow_mut().take().expect("view built");
        let mut vcx = VisualTestContext::from_window(handle.into(), cx);
        vcx.run_until_parked();

        refresh(&s, &mut vcx);
        draw(&mut vcx);

        for selector in [
            "board-header",
            "board-refresh",
            "waiting-0",
            "pr-0",
            "deploy-0",
            "deploy-0-history",
            "deploy-0-dot-0",
            "deploy-0-dot-1",
            "deploy-0-dot-2",
            "deploy-0-dot-3",
        ] {
            assert!(vcx.debug_bounds(selector).is_some(), "{selector}");
        }
        let pr_bounds = vcx.debug_bounds("pr-0").expect("pr-0");
        assert!(pr_bounds.size.width > px(0.));
        assert!(pr_bounds.right() <= px(760.));
        assert_eq!(view.read_with(&vcx, |v, cx| v.ci_chips(cx)), ["✗"]);
    }

    #[test]
    fn running_chips_do_not_prefix_text_bullet() {
        assert_eq!(ci_chip(CiState::Running), ("Running", Tone::Busy));
        let in_progress = run_of(9, RunStatus::InProgress, None);
        assert_eq!(run_chip(&in_progress), ("Running".to_string(), Tone::Busy));
    }
}
