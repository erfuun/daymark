//! The main window: a sidebar (Today, Upcoming, Board, Briefings, Settings) and the section on
//! the right. Board and Briefings are placeholders until their views exist.

use gpui::{div, prelude::*, px, Context, Entity, SharedString, Subscription, Window};
use gpui_component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use super::settings_view::{SettingsSaved, SettingsView};
use super::tasks_view::{TasksMode, TasksView};
use super::{apply_theme, UiDeps};

/// A sidebar entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Today's open tasks and Done today.
    Today,
    /// The next 7 days.
    Upcoming,
    /// The GitHub board (placeholder).
    Board,
    /// Past morning briefings (placeholder).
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
    settings: Entity<SettingsView>,
    _subscriptions: Vec<Subscription>,
}

impl MainWindow {
    /// Builds the window's views and follows the system light/dark setting.
    pub fn new(deps: UiDeps, window: &mut Window, cx: &mut Context<Self>) -> MainWindow {
        apply_theme(window, cx);
        let appearance = window.observe_window_appearance(apply_theme);
        let problems = cx.observe(&deps.problems, |_, _, cx| cx.notify());
        let tasks = {
            let deps = deps.clone();
            cx.new(|cx| TasksView::new(deps, window, cx))
        };
        let settings = {
            let deps = deps.clone();
            cx.new(|cx| SettingsView::new(deps, window, cx))
        };
        // A new day start can move today: re-read the lists after a save.
        let saved = cx.subscribe(&settings, |this, _, _: &SettingsSaved, cx| {
            this.reload_tasks(cx)
        });
        tracing::info!("main window views ready");
        MainWindow {
            deps,
            section: Section::Today,
            tasks,
            settings,
            _subscriptions: vec![appearance, problems, saved],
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
        tracing::info!("showing {}", section.label());
        cx.notify();
    }

    /// Re-reads the task lists (after a day tick).
    pub fn reload_tasks(&mut self, cx: &mut Context<Self>) {
        self.tasks.update(cx, |v, cx| v.reload(cx));
    }

    fn placeholder(
        &self,
        title: &'static str,
        body: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let github = self.deps.problems.read(cx).github.clone();
        v_flex()
            .p_6()
            .gap_3()
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().text_color(muted).child(body))
            .children(github.map(|e| {
                div().text_sm().text_color(cx.theme().danger).child(format!(
                    "GitHub is not connected: {e}. Run `gh auth login` in a terminal, then \
                     restart Daymark."
                ))
            }))
    }
}

impl Render for MainWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problems = self.deps.problems.read(cx);
        let attention =
            problems.settings.is_some() || problems.hotkey.is_some() || problems.logging.is_some();
        let items = Section::ALL.map(|section| {
            let label: SharedString = if section == Section::Settings && attention {
                "Settings  •".into()
            } else {
                section.label().into()
            };
            SidebarMenuItem::new(label)
                .active(self.section == section)
                .on_click(cx.listener(move |this, _, _, cx| this.show_section(section, cx)))
        });
        let content = match self.section {
            Section::Today | Section::Upcoming => self.tasks.clone().into_any_element(),
            Section::Settings => self.settings.clone().into_any_element(),
            Section::Board => self
                .placeholder("Board", "Your GitHub board arrives in a later version.", cx)
                .into_any_element(),
            Section::Briefings => self
                .placeholder(
                    "Briefings",
                    "Past morning briefings arrive in a later version.",
                    cx,
                )
                .into_any_element(),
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
