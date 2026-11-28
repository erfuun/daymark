//! The main window's views (the sidebar, Today with Done today, Upcoming and Settings) and the
//! quick capture box.
//!
//! Views never touch the engine on the UI thread. Every read and write goes through
//! [`Rt::run`]; the views re-read their data after each change and after each day tick.

mod capture;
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

use daymark_core::Settings;
use gpui::{rgb, App, Entity, Hsla, Window};
use gpui_component::theme::Theme;

use crate::engine::Engine;
use crate::runtime::Rt;

pub use capture::{CaptureWindow, TaskAdded};
// `Section` is for callers outside `ui` (the tray and the board, Tasks 14-15).
#[allow(unused_imports)]
pub use main_window::{MainWindow, Section};

/// A future the UI awaits on its own (foreground) executor.
pub type UiFuture<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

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
    /// Wakes the board poll loop early, after a settings change it should pick up.
    pub wake_board: Arc<tokio::sync::Notify>,
}

/// Problems found at startup (or later) that the user should know about.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Problems {
    /// Why `settings.toml` was not used. Cleared by the first successful save.
    pub settings: Option<String>,
    /// Why the configured hotkey is not active. Cleared when a new hotkey registers.
    pub hotkey: Option<String>,
    /// Why GitHub is not connected.
    pub github: Option<String>,
    /// Why the log file could not be opened.
    pub logging: Option<String>,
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
