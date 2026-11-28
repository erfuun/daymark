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

/// The brand accent, used for primary actions and highlights in both themes.
const ACCENT: u32 = 0xFE8604;
/// Background navy from the brand mark; text on the accent uses it too.
const NAVY: u32 = 0x010614;
/// Dark-theme surfaces, between the navy and `#0E1223`.
const DARK_SURFACE: u32 = 0x0A0E1C;
const DARK_RAISED: u32 = 0x0E1223;

/// Follows the Windows light/dark setting and applies the brand colours on top.
///
/// Call it again whenever the window appearance changes: switching mode reloads the stock
/// theme, which drops the brand overrides.
pub fn apply_theme(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    // A separate update: the mode switch above reloads the colours (see `Theme::update`).
    Theme::update(cx, |theme| {
        let accent: Hsla = rgb(ACCENT).into();
        let navy: Hsla = rgb(NAVY).into();
        let tint = Hsla { a: 0.16, ..accent };
        theme.primary = accent;
        theme.primary_hover = Hsla {
            l: (accent.l + 0.06).min(1.),
            ..accent
        };
        theme.primary_active = Hsla {
            l: (accent.l - 0.06).max(0.),
            ..accent
        };
        // Navy, not white, on the orange: white on #FE8604 is hard to read.
        theme.primary_foreground = navy;
        // Resolved from `primary` when the theme loads, so they need setting too.
        theme.button_primary = theme.primary;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.button_primary_foreground = navy;
        theme.ring = accent;
        theme.sidebar_primary = accent;
        theme.sidebar_primary_foreground = navy;
        theme.sidebar_accent = tint;
        theme.list_active = tint;
        theme.list_active_border = accent;
        if theme.is_dark() {
            theme.background = rgb(DARK_SURFACE).into();
            theme.sidebar = navy;
            theme.popover = rgb(DARK_RAISED).into();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::is_web_link;

    #[test]
    fn only_web_links_open() {
        assert!(is_web_link("https://github.com/acme/api/pull/1"));
        assert!(is_web_link("HTTP://example.test"));
        assert!(!is_web_link("C:\\Windows\\System32\\calc.exe"));
        assert!(!is_web_link("file:///C:/x"));
        assert!(!is_web_link("https://a b"));
    }
}
