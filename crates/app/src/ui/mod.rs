//! The main window's views (the sidebar, Today with Done today, Upcoming, the GitHub board, the
//! briefing screen with its history, and Settings) and the quick capture box.
//!
//! Views never touch the engine on the UI thread. Every read and write goes through
//! [`Rt::run`]; the views re-read their data after each change and after each day tick.

mod board;
mod briefing;
mod capture;
mod gh_setup;
mod main_window;
mod primitives;
mod settings_view;
mod task_row;
mod tasks_view;
#[cfg(test)]
mod test_support;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use daymark_core::{Clock, Settings};
use daymark_github::{GhError, GitHubSource};
use gpui::{rgb, App, Entity, Hsla, Window};
use gpui_component::theme::Theme;

use crate::engine::Engine;
use crate::runtime::Rt;

pub use board::{tray_tooltip, BoardModel};
pub use briefing::BriefingInbox;
pub use capture::{CaptureWindow, TaskAdded};
pub use gh_setup::connect_github;
pub use main_window::MainWindow;

/// A future the UI awaits on its own (foreground) executor.
pub type UiFuture<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

/// Connects to GitHub: token discovery through `gh`, then the client. Blocking (it runs `gh`),
/// so only ever called through [`connect_github`]. Tests pass one over a fake runner.
pub type GhConnector =
    Arc<dyn Fn() -> Result<Arc<dyn GitHubSource>, GhError> + Send + Sync + 'static>;

/// OS integrations the Settings view applies. The app implements them with the shell thread
/// and the registry; tests use a fake.
pub trait SystemHooks {
    /// Makes `hotkey` the global hotkey. On `Err` the old hotkey stays registered (or, after a
    /// "busy" timeout, the change may still land later). Must not block the UI thread.
    fn set_hotkey(&self, hotkey: &str, cx: &mut App) -> UiFuture<Result<(), String>>;
    /// Adds or removes the start-with-Windows entry. Must not block the UI thread.
    fn set_autostart(&self, enabled: bool, cx: &mut App) -> UiFuture<Result<(), String>>;
}

/// What the views need from the app.
#[derive(Clone)]
pub struct UiDeps {
    /// The engine, only ever called through `rt`.
    pub engine: Arc<Engine>,
    /// The runtime the engine runs on.
    pub rt: Rt,
    /// The settings in effect, shared with the engine.
    pub settings: Arc<RwLock<Settings>>,
    /// Where `settings.toml` lives.
    pub settings_path: PathBuf,
    /// Hotkey and autostart.
    pub hooks: Rc<dyn SystemHooks>,
    /// Startup problems the user should see. Shared, so a problem found after the window opened
    /// (GitHub discovery takes a while) still shows up.
    pub problems: Entity<Problems>,
    /// Wakes the board poll loop early, after a settings change it should pick up, or once
    /// GitHub connects.
    pub wake_board: Arc<tokio::sync::Notify>,
    /// The clock the engine uses, for "Updated 3 min ago" and the rate-limit time.
    pub clock: Arc<dyn Clock>,
    /// The board snapshot on screen, shared by the Board view, the sidebar badge and the tray
    /// tooltip.
    pub board: Entity<BoardModel>,
    /// How "Try again" on the GitHub setup screen connects.
    pub connect_gh: GhConnector,
    /// A new day's briefing waiting for the main window, and whether that window is shown (not
    /// in the tray). `MainWindow` checks for minimized itself.
    pub inbox: Entity<BriefingInbox>,
}

/// Problems found at startup (or later) that the user should know about.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Problems {
    /// Why `settings.toml` was not used. Cleared by the first successful save.
    pub settings: Option<String>,
    /// Why the configured hotkey is not active. Cleared when a new hotkey registers.
    pub hotkey: Option<String>,
    /// Why GitHub is not connected. Set when token discovery failed; cleared once "Try again"
    /// connects. While it is set the Board shows the setup screen.
    pub github: Option<GhError>,
    /// Why the log file could not be opened.
    pub logging: Option<String>,
}

/// Whether `link` is safe to hand to the shell: only web links, never a path or a program.
pub(crate) fn is_web_link(link: &str) -> bool {
    let lower = link.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !link.contains(char::is_whitespace)
}

/// Obsidian & Amber (dark) and Alabaster & Amber (light) surface and semantic tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UiPalette {
    pub chrome: Hsla,
    pub workspace: Hsla,
    pub elevated: Hsla,
    pub control: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub border: Hsla,
    pub popup_border: Hsla,
    pub subtle_divider: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub carry_bg: Hsla,
    pub carry_fg: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
}

fn alpha_rgb(hex: u32, a: f32) -> Hsla {
    Hsla::from(rgb(hex)).alpha(a)
}

impl UiPalette {
    pub(crate) fn dark() -> Self {
        Self {
            chrome: rgb(0x090B0F).into(),
            workspace: rgb(0x101218).into(),
            elevated: rgb(0x151821).into(),
            control: rgb(0x141720).into(),
            hover: alpha_rgb(0xFFFFFF, 0.05),
            active: alpha_rgb(0xFFFFFF, 0.075),
            border: alpha_rgb(0xFFFFFF, 0.08),
            popup_border: alpha_rgb(0xFFFFFF, 0.14),
            subtle_divider: alpha_rgb(0xFFFFFF, 0.05),
            text: rgb(0xECEEF2).into(),
            muted: rgb(0x7B8291).into(),
            accent: rgb(0xFE8604).into(),
            accent_fg: rgb(0x090B0F).into(),
            carry_bg: alpha_rgb(0xFE8604, 0.13),
            carry_fg: rgb(0xFFA23A).into(),
            success: rgb(0x22C55E).into(),
            warning: rgb(0xF59E0B).into(),
            danger: rgb(0xEF4444).into(),
        }
    }

    pub(crate) fn light() -> Self {
        Self {
            chrome: rgb(0xF3F4F7).into(),
            workspace: rgb(0xFFFFFF).into(),
            elevated: rgb(0xF9FAFB).into(),
            control: rgb(0xFFFFFF).into(),
            hover: alpha_rgb(0x0F172A, 0.045),
            active: alpha_rgb(0x0F172A, 0.07),
            border: alpha_rgb(0x0F172A, 0.09),
            popup_border: alpha_rgb(0x0F172A, 0.14),
            subtle_divider: alpha_rgb(0x0F172A, 0.06),
            text: rgb(0x111318).into(),
            muted: rgb(0x636A79).into(),
            accent: rgb(0xE57600).into(),
            accent_fg: rgb(0x090B0F).into(),
            carry_bg: alpha_rgb(0xE57600, 0.12),
            carry_fg: rgb(0xB85A00).into(),
            success: rgb(0x16A34A).into(),
            warning: rgb(0xD97706).into(),
            danger: rgb(0xDC2626).into(),
        }
    }
}

/// Returns the active dark or light [`UiPalette`] for the current theme.
pub(crate) fn palette(cx: &App) -> UiPalette {
    if Theme::global(cx).is_dark() {
        UiPalette::dark()
    } else {
        UiPalette::light()
    }
}

/// Applies the full Obsidian & Amber / Alabaster & Amber palette onto `ThemeColor`.
pub(crate) fn apply_palette_to_theme(theme: &mut Theme) {
    let is_dark = theme.is_dark();
    let p = if is_dark {
        UiPalette::dark()
    } else {
        UiPalette::light()
    };
    let (accent_hover, accent_active): (Hsla, Hsla) = if is_dark {
        (rgb(0xFF9929).into(), rgb(0xDF7400).into())
    } else {
        (rgb(0xFE8604).into(), rgb(0xC96600).into())
    };

    let colors = &mut theme.colors;
    colors.background = p.chrome;
    colors.title_bar = p.chrome;
    colors.title_bar_border = p.border;
    colors.sidebar = p.chrome;
    colors.sidebar_border = p.border;
    colors.sidebar_foreground = p.text;
    colors.sidebar_accent = p.active;
    colors.sidebar_accent_foreground = p.text;
    colors.sidebar_primary = p.accent;
    colors.sidebar_primary_foreground = p.accent_fg;

    colors.popover = p.elevated;
    colors.popover_foreground = p.text;
    colors.group_box = p.elevated;
    colors.group_box_foreground = p.text;

    colors.accent = p.hover;
    colors.accent_foreground = p.text;
    colors.button = p.control;
    colors.button_hover = p.hover;
    colors.button_active = p.active;
    colors.button_foreground = p.text;
    colors.secondary = p.control;
    colors.secondary_hover = p.hover;
    colors.secondary_active = p.active;
    colors.secondary_foreground = p.text;
    colors.button_secondary = p.control;
    colors.button_secondary_hover = p.hover;
    colors.button_secondary_active = p.active;
    colors.button_secondary_foreground = p.text;

    colors.border = p.border;
    colors.input = p.border;
    colors.foreground = p.text;
    colors.muted = p.elevated;
    colors.muted_foreground = p.muted;

    colors.list = p.workspace;
    colors.list_hover = p.hover;
    colors.list_active = p.active;
    colors.list_active_border = p.accent;

    colors.primary = p.accent;
    colors.primary_hover = accent_hover;
    colors.primary_active = accent_active;
    colors.primary_foreground = p.accent_fg;
    colors.button_primary = p.accent;
    colors.button_primary_hover = accent_hover;
    colors.button_primary_active = accent_active;
    colors.button_primary_foreground = p.accent_fg;

    colors.ring = p.accent;
    colors.caret = p.accent;
    colors.success = p.success;
    colors.warning = p.warning;
    colors.danger = p.danger;
}

/// Follows the Windows light/dark setting and applies the Obsidian & Amber overrides on top.
///
/// Call it again whenever the window appearance changes: switching mode reloads the stock
/// theme, which drops the brand overrides.
pub fn apply_theme(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    // A separate update: the mode switch above reloads the colours (see `Theme::update`).
    Theme::update(cx, apply_palette_to_theme);
}

#[cfg(test)]
mod tests {
    use gpui::{div, prelude::*, rgb, AssetSource, Context, Render, TestAppContext, Window};
    use gpui_component::theme::{Theme, ThemeMode};
    use gpui_component::{v_flex, IconNamed as _};

    use super::primitives::{
        callout_banner, count_pill, empty_state, hairline, section_header, status_dot, status_pill,
        view_header,
    };
    use super::test_support::{draw, open};
    use super::{apply_palette_to_theme, apply_theme, is_web_link, palette};

    #[test]
    fn only_web_links_open() {
        assert!(is_web_link("https://github.com/acme/api/pull/1"));
        assert!(is_web_link("HTTP://example.test"));
        assert!(!is_web_link("C:\\Windows\\System32\\calc.exe"));
        assert!(!is_web_link("file:///C:/x"));
        assert!(!is_web_link("https://a b"));
    }

    #[test]
    fn all_used_icons_load_from_assets() {
        use gpui_kit_assets::IconName as KitIcon;

        let kit_icons = [
            KitIcon::Sunrise,
            KitIcon::Sun,
            KitIcon::CalendarDays,
            KitIcon::GitPullRequest,
            KitIcon::FileText,
            KitIcon::Settings,
            KitIcon::ChevronRight,
            KitIcon::ChevronDown,
            KitIcon::Ellipsis,
            KitIcon::ExternalLink,
            KitIcon::RefreshCw,
            KitIcon::Copy,
            KitIcon::Check,
            KitIcon::Plus,
            KitIcon::Github,
            KitIcon::CircleCheck,
        ];
        for icon in kit_icons {
            let path = icon.path();
            let bytes = gpui_kit_assets::AllAssets
                .load(&path)
                .expect("asset load should succeed")
                .unwrap_or_else(|| panic!("missing asset for {path}"));
            assert!(!bytes.is_empty(), "empty SVG asset for {path}");
        }

        let window_icons = [
            gpui_component::IconName::WindowMinimize,
            gpui_component::IconName::WindowMaximize,
            gpui_component::IconName::WindowRestore,
            gpui_component::IconName::WindowClose,
        ];
        for icon in window_icons {
            let path = icon.path();
            let bytes = gpui_kit_assets::AllAssets
                .load(&path)
                .expect("asset load should succeed")
                .unwrap_or_else(|| panic!("missing asset for {path}"));
            assert!(!bytes.is_empty(), "empty SVG asset for {path}");
        }
    }

    #[gpui::test]
    fn palette_dark_and_light_keep_contrast_and_distinct_surfaces(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);

        cx.update(|cx| {
            let theme = Theme::global_mut(cx);
            theme.mode = ThemeMode::Dark;
            apply_palette_to_theme(theme);

            let dark = palette(cx);
            let theme = Theme::global(cx);
            assert_ne!(dark.chrome, dark.workspace);
            assert_eq!(dark.workspace, rgb(0x101218).into());
            assert_eq!(dark.chrome, rgb(0x090B0F).into());
            assert_eq!(theme.primary_foreground, rgb(0x090B0F).into());
            assert_eq!(theme.button_primary_foreground, rgb(0x090B0F).into());
            assert_eq!(theme.sidebar, dark.chrome);
            assert_eq!(theme.sidebar_accent, dark.active);
            assert_eq!(theme.title_bar, dark.chrome);
            assert_eq!(theme.colors.list, dark.workspace);
            assert_eq!(theme.foreground, dark.text);
            assert_eq!(theme.muted_foreground, dark.muted);
            assert_eq!(theme.ring, dark.accent);
            assert_eq!(theme.caret, dark.accent);
            assert_eq!(theme.success, dark.success);
            assert_eq!(theme.warning, dark.warning);
            assert_eq!(theme.danger, dark.danger);
        });

        cx.update(|cx| {
            let theme = Theme::global_mut(cx);
            theme.mode = ThemeMode::Light;
            apply_palette_to_theme(theme);

            let light = palette(cx);
            let theme = Theme::global(cx);
            assert_ne!(light.chrome, light.workspace);
            assert_eq!(light.workspace, rgb(0xFFFFFF).into());
            assert_eq!(light.chrome, rgb(0xF3F4F7).into());
            assert_eq!(theme.primary_foreground, rgb(0x090B0F).into());
            assert_eq!(theme.button_primary_foreground, rgb(0x090B0F).into());
            assert_eq!(theme.sidebar, light.chrome);
            assert_eq!(theme.sidebar_accent, light.active);
            assert_eq!(theme.title_bar, light.chrome);
            assert_eq!(theme.colors.list, light.workspace);
            assert_eq!(theme.foreground, light.text);
            assert_eq!(theme.muted_foreground, light.muted);
            assert_eq!(theme.ring, light.accent);
            assert_eq!(theme.caret, light.accent);
            assert_eq!(theme.success, light.success);
            assert_eq!(theme.warning, light.warning);
            assert_eq!(theme.danger, light.danger);
        });
    }

    struct PrimitivesHarness;

    impl Render for PrimitivesHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = palette(cx);
            v_flex()
                .p_4()
                .gap_3()
                .bg(p.workspace)
                .child(view_header(
                    "Today",
                    "Monday, 2 Mar",
                    Some(div().child("Action").into_any_element()),
                    cx,
                ))
                .child(section_header("Open", Some(3), cx))
                .child(count_pill(3, cx))
                .child(hairline(cx))
                .child(status_dot(p.success))
                .child(status_pill("Passing", p.success, cx))
                .child(callout_banner("Check settings", p.warning, cx))
                .child(empty_state(
                    gpui_kit_assets::IconName::CircleCheck,
                    "All clear",
                    Some("Press Ctrl+Alt+Space to capture".into()),
                    cx,
                ))
        }
    }

    #[gpui::test]
    fn primitives_render_without_panics(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (_, vcx) = open(cx, |window, cx| {
            apply_theme(window, cx);
            PrimitivesHarness
        });
        draw(vcx);
    }
}
