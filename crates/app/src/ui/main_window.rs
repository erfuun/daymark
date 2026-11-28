//! The main window: a sidebar (Today, Upcoming, Board, Briefings, Settings) and the section on
//! the right. A new day's briefing from the [`BriefingInbox`](super::BriefingInbox) opens on
//! Briefings once the window is on screen (Ruling 34).

use std::rc::Rc;

use daymark_core::Briefing;
use gpui::{div, prelude::*, px, Context, Entity, SharedString, Subscription, Window};
use gpui_component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_component::{h_flex, ActiveTheme as _};

use super::board::{board_badge, BoardView};
use super::briefing::{BriefingDismissed, BriefingKind, BriefingView};
use super::settings_view::{SettingsSaved, SettingsView};
use super::tasks_view::{TasksMode, TasksView, WrapUpRequested};
use super::{apply_theme, UiDeps};
use crate::window::{hide_window, is_minimized};

/// Says whether the window is minimized. Win32 `IsIconic` in the app; tests inject a fake.
type MinimizedProbe = Rc<dyn Fn(&Window) -> bool>;

/// A sidebar entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Today's open tasks and Done today.
    Today,
    /// The next 7 days.
    Upcoming,
    /// The GitHub board, or the GitHub setup screen while not connected.
    Board,
    /// The morning briefing, the wrap-up and past briefings.
    Briefings,
    /// Settings.
    Settings,
}

impl Section {
    const ALL: [Section; 5] = [
        Section::Today,
        Section::Upcoming,
        Section::Board,
        Section::Briefings,
        Section::Settings,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Today => "Today",
            Section::Upcoming => "Upcoming",
            Section::Board => "Board",
            Section::Briefings => "Briefings",
            Section::Settings => "Settings",
        }
    }
}

/// The main window's root view.
pub struct MainWindow {
    deps: UiDeps,
    section: Section,
    tasks: Entity<TasksView>,
    board: Entity<BoardView>,
    settings: Entity<SettingsView>,
    briefing: Entity<BriefingView>,
    minimized: MinimizedProbe,
    _subscriptions: Vec<Subscription>,
}

impl MainWindow {
    /// Builds the window's views and follows the system light/dark setting.
    pub fn new(deps: UiDeps, window: &mut Window, cx: &mut Context<Self>) -> MainWindow {
        apply_theme(window, cx);
        // Closing hides to the tray, and the inbox learns the window is off screen.
        let inbox = deps.inbox.clone();
        window.on_window_should_close(cx, move |window, cx| {
            hide_window(window);
            inbox.update(cx, |i, cx| i.set_main_visible(false, cx));
            false
        });
        let appearance = window.observe_window_appearance(apply_theme);
        let problems = cx.observe(&deps.problems, |_, _, cx| cx.notify());
        // The Board entry's badge follows the board on screen.
        let board_changed = cx.observe(&deps.board, |_, _, cx| cx.notify());
        let tasks = {
            let deps = deps.clone();
            cx.new(|cx| TasksView::new(deps, window, cx))
        };
        let board = {
            let deps = deps.clone();
            cx.new(|cx| BoardView::new(deps, window, cx))
        };
        let settings = {
            let deps = deps.clone();
            cx.new(|cx| SettingsView::new(deps, window, cx))
        };
        let briefing = {
            let deps = deps.clone();
            cx.new(|cx| BriefingView::new(deps, cx))
        };
        // A new day start can move today: re-read the lists after a save.
        let saved = cx.subscribe(&settings, |this, _, _: &SettingsSaved, cx| {
            this.reload_tasks(cx)
        });
        let wrap_up = cx.subscribe(&tasks, |this, _, _: &WrapUpRequested, cx| this.wrap_up(cx));
        let dismissed = cx.subscribe(&briefing, |this, _, _: &BriefingDismissed, cx| {
            this.dismiss_briefing(cx)
        });
        // A new day's briefing, or the window coming on screen with one waiting.
        let inbox = cx.observe_in(&deps.inbox, window, |this, _, window, cx| {
            this.take_briefing(window, cx)
        });
        // Restoring a minimized window from the taskbar does not go through `show_main`. A
        // briefing that waited while it was minimized opens on whichever comes last: the
        // activation, or GPUI's visibility report. Windows can send `WM_ACTIVATE` while the
        // window is still iconic. GPUI reports visibility (`IsWindowVisible && !IsIconic`)
        // after `WM_SIZE`, once the restore is done.
        let activated = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.take_briefing(window, cx);
            }
        });
        let restored = cx.observe_window_visibility(window, |this, visibility, window, cx| {
            if visibility.is_visible() {
                this.take_briefing(window, cx);
            }
        });
        tracing::info!("main window views ready");
        MainWindow {
            deps,
            section: Section::Today,
            tasks,
            board,
            settings,
            briefing,
            minimized: Rc::new(is_minimized),
            _subscriptions: vec![
                appearance,
                problems,
                board_changed,
                saved,
                wrap_up,
                dismissed,
                inbox,
                activated,
                restored,
            ],
        }
    }

    /// Shows `section`.
    pub fn show_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        let mode = match section {
            Section::Upcoming => Some(TasksMode::Upcoming),
            Section::Today => Some(TasksMode::Today),
            _ => None,
        };
        if let Some(mode) = mode {
            self.tasks.update(cx, |v, cx| {
                v.set_mode(mode, cx);
                v.reload(cx);
            });
        }
        if section == Section::Briefings {
            self.briefing.update(cx, |v, cx| v.reload_days(cx));
        }
        tracing::info!("showing {}", section.label());
        cx.notify();
    }

    /// Re-reads the task lists (after a day tick).
    pub fn reload_tasks(&mut self, cx: &mut Context<Self>) {
        self.tasks.update(cx, |v, cx| v.reload(cx));
    }

    /// The number on the Board entry: items waiting on you, while GitHub is connected.
    fn board_badge(&self, cx: &gpui::App) -> Option<usize> {
        let connected = self.deps.problems.read(cx).github.is_none();
        board_badge(connected, self.deps.board.read(cx).snapshot())
    }

    /// Takes the inbox's briefing once the window is on screen, opens it and records it as
    /// seen, so a restart does not offer it again (Ruling 35). On screen means shown (not in
    /// the tray) and not minimized: a minimized window leaves it waiting, unseen. Every
    /// briefing from the inbox comes through here, so Dismiss needs no record of its own.
    fn take_briefing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if (self.minimized)(window) {
            return;
        }
        let inbox = self.deps.inbox.clone();
        let Some(briefing) = inbox.update(cx, |i, _| i.take_if_visible()) else {
            return;
        };
        let (engine, day) = (self.deps.engine.clone(), briefing.day);
        let mark = self
            .deps
            .rt
            .run(async move { engine.mark_briefing_seen(day) });
        cx.spawn(async move |_, _| match mark.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("could not record the briefing for {day} as seen: {e}"),
            Err(e) => tracing::error!("briefing seen: {e}"),
        })
        .detach();
        self.open_briefing(briefing, cx);
    }

    /// Shows a new day's briefing on Briefings.
    fn open_briefing(&mut self, briefing: Briefing, cx: &mut Context<Self>) {
        tracing::info!("opening the briefing for {}", briefing.day);
        self.briefing
            .update(cx, |v, cx| v.show(briefing, BriefingKind::Saved, cx));
        self.show_section(Section::Briefings, cx);
    }

    /// Wrap up day: today so far on Briefings, not stored.
    fn wrap_up(&mut self, cx: &mut Context<Self>) {
        self.briefing.update(cx, |v, cx| v.wrap_up(cx));
        self.show_section(Section::Briefings, cx);
    }

    /// Dismiss: nothing stays waiting, and Today shows.
    fn dismiss_briefing(&mut self, cx: &mut Context<Self>) {
        self.deps.inbox.update(cx, |i, _| i.clear());
        self.show_section(Section::Today, cx);
    }
}

impl Render for MainWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problems = self.deps.problems.read(cx);
        let attention =
            problems.settings.is_some() || problems.hotkey.is_some() || problems.logging.is_some();
        let badge = self.board_badge(cx);
        let items = Section::ALL.map(|section| {
            let label: SharedString = if section == Section::Settings && attention {
                "Settings  •".into()
            } else {
                section.label().into()
            };
            let item = SidebarMenuItem::new(label)
                .active(self.section == section)
                .on_click(cx.listener(move |this, _, _, cx| this.show_section(section, cx)));
            match badge {
                Some(n) if section == Section::Board => item.suffix(move |_, cx| {
                    div()
                        .debug_selector(|| "board-badge".into())
                        .px_1p5()
                        .rounded_full()
                        .text_xs()
                        .bg(cx.theme().primary)
                        .text_color(cx.theme().primary_foreground)
                        .child(n.to_string())
                }),
                _ => item,
            }
        });
        let content = match self.section {
            Section::Today | Section::Upcoming => self.tasks.clone().into_any_element(),
            Section::Settings => self.settings.clone().into_any_element(),
            Section::Board => self.board.clone().into_any_element(),
            Section::Briefings => self.briefing.clone().into_any_element(),
        };
        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                Sidebar::new("sidebar")
                    .w(px(200.))
                    .collapsible(false)
                    .header(
                        div()
                            .px_2()
                            .py_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .child("Daymark"),
                    )
                    .child(SidebarMenu::new().children(items)),
            )
            .child(div().flex_1().h_full().child(content))
    }
}

#[cfg(test)]
impl MainWindow {
    pub fn tasks_view(&self) -> Entity<TasksView> {
        self.tasks.clone()
    }

    pub fn settings_view(&self) -> Entity<SettingsView> {
        self.settings.clone()
    }

    pub fn shown_board_badge(&self, cx: &gpui::App) -> Option<usize> {
        self.board_badge(cx)
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn briefing_view(&self) -> Entity<BriefingView> {
        self.briefing.clone()
    }

    pub fn set_minimized_probe(&mut self, probe: MinimizedProbe) {
        self.minimized = probe;
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::ui::test_support::{draw, open, setup, setup_with_github};

    #[gpui::test]
    async fn board_badge_counts_waiting_items(cx: &mut TestAppContext) {
        use daymark_core::github::{ItemKind, RepoRef, WaitReason, WorkItem};
        use daymark_github::GhError;
        let s = setup_with_github(cx);
        let item = |n| WorkItem {
            kind: ItemKind::PullRequest,
            reason: WaitReason::ReviewRequested,
            repo: RepoRef::parse("owner/name").unwrap(),
            number: n,
            title: format!("Waiting {n}"),
            url: format!("https://github.com/owner/name/pull/{n}"),
            author: "someone".into(),
            updated_at: "2026-03-02T05:00:00Z".parse().unwrap(),
        };
        s.gh.set_waiting_on_me(Ok(vec![item(1), item(2)]));
        let deps = s.deps.clone();
        let (main, cx) = open(cx, move |window, cx| MainWindow::new(deps, window, cx));
        cx.run_until_parked();
        assert_eq!(main.read_with(cx, |m, cx| m.shown_board_badge(cx)), None);

        s.deps.board.update(cx, |b, cx| drop(b.refresh(cx)));
        cx.run_until_parked();
        assert_eq!(main.read_with(cx, |m, cx| m.shown_board_badge(cx)), Some(2));
        draw(cx);
        assert!(cx.debug_bounds("board-badge").is_some());

        // A failed section counts as nothing, not as the last good number.
        s.gh.set_waiting_on_me(Err(GhError::Network("x".into())));
        s.deps.board.update(cx, |b, cx| drop(b.refresh(cx)));
        cx.run_until_parked();
        assert_eq!(main.read_with(cx, |m, cx| m.shown_board_badge(cx)), None);
        draw(cx);
        assert!(cx.debug_bounds("board-badge").is_none());
    }

    /// Ruling 27: a later day start must not send today back behind the last rollover.
    #[gpui::test]
    async fn later_day_start_never_moves_today_behind_rollover(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let engine = s.deps.engine.clone();
        // 05:00 on D, with the default 04:00 day start: today is D.
        s.clock
            .set("2026-03-02T05:00:00+03:30[Asia/Tehran]".parse().unwrap());
        let d = engine.today();
        engine.tick().await.unwrap();

        let deps = s.deps.clone();
        let (main, cx) = open(cx, move |window, cx| MainWindow::new(deps, window, cx));
        cx.run_until_parked();
        let (tasks, settings) = main.read_with(cx, |m, _| (m.tasks_view(), m.settings_view()));

        // Save a 06:00 day start through the Settings view.
        let day_start = settings.read_with(cx, |v, _| v.day_start_input());
        cx.update(|window, cx| day_start.update(cx, |i, cx| i.set_value("6", window, cx)));
        cx.update(|window, cx| settings.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert_eq!(s.deps.settings.read().unwrap().day_start_hour, 6);

        // Add a task from the Today input: it lands on D, not D-1.
        let input = tasks.read_with(cx, |v, _| v.add_input());
        cx.update(|window, cx| input.update(cx, |i, cx| i.focus(window, cx)));
        cx.simulate_input("Review PR");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let on_d = engine.tasks_on(d).unwrap();
        assert_eq!(on_d.len(), 1, "the task is on D");
        assert_eq!(on_d[0].day, d);

        // Past the new boundary the next tick finds rollover already done for D, and the task
        // is still in Today, not carried over.
        s.clock
            .set("2026-03-02T06:30:00+03:30[Asia/Tehran]".parse().unwrap());
        engine.tick().await.unwrap();
        main.update(cx, |m, cx| m.reload_tasks(cx));
        cx.run_until_parked();
        assert_eq!(tasks.read_with(cx, |v, _| v.open_titles()), ["Review PR"]);
        assert_eq!(tasks.read_with(cx, |v, _| v.open_badges()), [None]);
        assert_eq!(engine.tasks_on(d).unwrap()[0].carried_over, 0);
    }
}
