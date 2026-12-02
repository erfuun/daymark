//! A minimal Settings view: edits `Settings`, saves `settings.toml` and applies the change live.
//!
//! Saving:
//! 1. Reads and validates the form. Nothing changes if it is invalid.
//! 2. A changed hotkey goes to the shell thread first. If it fails (including "busy"), the old
//!    hotkey is kept in the file and in the form, and the reason is shown.
//! 3. On the first save after a malformed `settings.toml`, that file is copied to
//!    `settings.toml.bak`, so hand edits are never lost. A failed copy aborts the save.
//! 4. Writes the file atomically, then updates the engine's settings (day start, poll interval,
//!    watched repos apply from the next tick or refresh).
//! 5. A changed autostart flag goes to the registry (skipped in debug builds).

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use daymark_core::{Settings, WatchedRepo};
use gpui::{div, prelude::*, px, Context, Entity, FontWeight, SharedString, Subscription, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::switch::Switch;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};

use super::primitives::{callout_banner, hairline, section_header, view_header};
use super::{palette, UiDeps};
use crate::settings_file::{backup_settings, save_settings};
use crate::shell::HOTKEY_BUSY;

/// One line of the watched-repos box: `owner/name[@branch][: workflow, workflow]`.
pub fn format_watched(w: &WatchedRepo) -> String {
    let mut line = w.repo.clone();
    if let Some(branch) = &w.branch {
        line.push('@');
        line.push_str(branch);
    }
    if !w.workflows.is_empty() {
        line.push_str(": ");
        line.push_str(&w.workflows.join(", "));
    }
    line
}

/// Parses one line written by [`format_watched`]. Repo names cannot hold `@` or `:` and git
/// branch names cannot hold `:`, so the separators are unambiguous.
pub fn parse_watched(line: &str) -> Result<WatchedRepo, String> {
    let (head, workflows) = match line.split_once(':') {
        Some((head, rest)) => (head, rest),
        None => (line, ""),
    };
    let (repo, branch) = match head.split_once('@') {
        Some((repo, branch)) => (repo.trim(), Some(branch.trim())),
        None => (head.trim(), None),
    };
    if branch == Some("") {
        return Err(format!("`{line}`: the branch after @ is empty"));
    }
    Ok(WatchedRepo {
        repo: repo.to_string(),
        workflows: workflows
            .split(',')
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect(),
        branch: branch.map(str::to_string),
    })
}

/// Emitted after settings were saved and applied, so views can re-read (the app day may move).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsSaved;

/// What the last save said.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    Info(String),
    Error(String),
}

/// The Settings view.
pub struct SettingsView {
    deps: UiDeps,
    /// The settings in effect (the last saved ones).
    current: Settings,
    hotkey: Entity<InputState>,
    day_start: Entity<InputState>,
    poll: Entity<InputState>,
    watched: Entity<TextareaState>,
    autostart: bool,
    saving: bool,
    /// After the tray was too busy to confirm a hotkey change: the saved hotkey, then each one
    /// asked for since. Any of them may be the one registered. The next save asks again.
    hotkey_unconfirmed: Vec<String>,
    notes: Vec<Note>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    /// Creates the form from the settings in effect.
    pub fn new(deps: UiDeps, window: &mut Window, cx: &mut Context<Self>) -> SettingsView {
        let current = deps
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut text =
            |value: String| cx.new(|cx| InputState::new(window, cx).default_value(value));
        let hotkey = text(current.hotkey.clone());
        let day_start = text(current.day_start_hour.to_string());
        let poll = text(current.poll_interval_secs.to_string());
        let lines: Vec<String> = current.watched.iter().map(format_watched).collect();
        let watched = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .placeholder("owner/name@branch: ci.yml, release.yml")
                .default_value(lines.join("\n"))
        });
        let observe = cx.observe(&deps.problems, |_, _, cx| cx.notify());
        SettingsView {
            deps,
            autostart: current.autostart,
            current,
            hotkey,
            day_start,
            poll,
            watched,
            saving: false,
            hotkey_unconfirmed: Vec::new(),
            notes: Vec::new(),
            _subscriptions: vec![observe],
        }
    }

    /// The settings the form describes, validated.
    fn read_form(&self, cx: &Context<Self>) -> Result<Settings, String> {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let day_start_hour = value(&self.day_start)
            .parse::<u8>()
            .map_err(|_| "Day starts at: enter an hour from 0 to 23".to_string())?;
        let poll_interval_secs = value(&self.poll)
            .parse::<u64>()
            .map_err(|_| "Poll interval: enter a number of seconds".to_string())?;
        let watched = self
            .watched
            .read(cx)
            .value()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(parse_watched)
            .collect::<Result<Vec<_>, _>>()?;
        let hotkey = value(&self.hotkey);
        if hotkey.is_empty() {
            return Err("Hotkey: enter a combination such as Ctrl+Alt+Space".into());
        }
        let settings = Settings {
            day_start_hour,
            hotkey,
            poll_interval_secs,
            autostart: self.autostart,
            watched,
        };
        // The same validation as loading the file.
        Settings::from_toml(&settings.to_toml()).map_err(|e| e.to_string())
    }

    /// Saves and applies the form.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let mut new = match self.read_form(cx) {
            Ok(settings) => settings,
            Err(e) => {
                self.notes = vec![Note::Error(e)];
                cx.notify();
                return;
            }
        };
        let old = self.current.clone();
        // Also ask again for an unchanged combination that is not known to be registered (it
        // failed at startup, or the last change was not confirmed): saving retries it.
        let retry =
            self.deps.problems.read(cx).hotkey.is_some() || !self.hotkey_unconfirmed.is_empty();
        let hotkey_request = (new.hotkey != old.hotkey || retry)
            .then(|| self.deps.hooks.set_hotkey(&new.hotkey, cx));
        let asked = new.hotkey.clone();
        let back_up = self.deps.problems.read(cx).settings.is_some();
        let UiDeps {
            rt,
            hooks,
            settings_path: path,
            settings: shared,
            problems,
            wake_board,
            ..
        } = self.deps.clone();
        self.saving = true;
        self.notes.clear();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let mut notes = Vec::new();
            let mut hotkey_changed = false;
            let mut hotkey_busy = false;
            if let Some(request) = hotkey_request {
                match request.await {
                    Ok(()) => {
                        hotkey_changed = true;
                        notes.push(Note::Info(format!("Hotkey is now {}.", new.hotkey)));
                    }
                    Err(e) => {
                        tracing::warn!("hotkey {} not applied: {e}", new.hotkey);
                        hotkey_busy = e == HOTKEY_BUSY;
                        notes.push(Note::Error(hotkey_failure(&new.hotkey, &old.hotkey, &e)));
                        // Never persist a hotkey the shell did not confirm.
                        new.hotkey = old.hotkey.clone();
                    }
                }
            }

            let to_save = new.clone();
            let persisted = rt
                .run(async move { persist(&path, &to_save, back_up, &shared) })
                .await
                .unwrap_or_else(|e| Err(format!("Not saved: {e}")));
            let saved = match persisted {
                Ok(backup) => {
                    tracing::info!("settings saved");
                    notes.push(Note::Info("Saved and applied.".into()));
                    if new.poll_interval_secs != old.poll_interval_secs
                        || new.watched != old.watched
                    {
                        // The board loop refreshes now instead of at the old interval.
                        wake_board.notify_one();
                        notes.push(Note::Info(
                            "The board refreshes now (later if GitHub asked Daymark to wait)."
                                .into(),
                        ));
                    }
                    if let Some(bak) = backup {
                        notes.push(Note::Info(format!(
                            "Your previous settings.toml was copied to {}.",
                            bak.display()
                        )));
                    }
                    true
                }
                Err(e) => {
                    tracing::warn!("{e}");
                    notes.push(Note::Error(e));
                    false
                }
            };

            if saved && new.autostart != old.autostart {
                let request = cx.update(|_, cx| hooks.set_autostart(new.autostart, cx));
                if let Ok(request) = request {
                    if let Err(e) = request.await {
                        tracing::warn!("{e}");
                        notes.push(Note::Error(format!("Start with Windows not changed: {e}")));
                    }
                }
            }

            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                if saved {
                    this.current = new.clone();
                } else if hotkey_changed {
                    // Registered but not written: it is still the hotkey in effect.
                    this.current.hotkey = new.hotkey.clone();
                }
                if hotkey_changed {
                    this.hotkey_unconfirmed.clear();
                } else if hotkey_busy {
                    // Keep every combination that may have landed, not just the latest.
                    let unconfirmed = &mut this.hotkey_unconfirmed;
                    for combo in [this.current.hotkey.clone(), asked] {
                        if !unconfirmed.contains(&combo) {
                            unconfirmed.push(combo);
                        }
                    }
                }
                let effective = this.current.hotkey.clone();
                this.hotkey
                    .update(cx, |i, cx| i.set_value(effective, window, cx));
                problems.update(cx, |p, cx| {
                    if saved && back_up {
                        p.settings = None;
                    }
                    if hotkey_changed {
                        p.hotkey = None;
                    }
                    cx.notify();
                });
                this.notes = notes;
                if saved {
                    cx.emit(SettingsSaved);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The line under the hotkey field: what is known about the registered hotkey.
    fn hotkey_hint(&self, problems: &super::Problems) -> (SharedString, bool) {
        if let Some((last, rest)) = self.hotkey_unconfirmed.split_last() {
            let which = match rest {
                [] => format!("{last} may not be registered"),
                [one] => format!("either {one} or {last} is active"),
                _ => format!("one of {} or {last} is active", rest.join(", ")),
            };
            return (
                format!(
                    "Unconfirmed: {which} (the tray was busy). Save again or restart Daymark \
                     to settle it."
                )
                .into(),
                true,
            );
        }
        match &problems.hotkey {
            Some(e) => (format!("Not active: {e}").into(), true),
            None => (format!("Active: {}", self.current.hotkey).into(), false),
        }
    }

    fn render_field(
        &self,
        label: &'static str,
        input: &Entity<InputState>,
        hint: Option<(SharedString, bool)>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(label),
            )
            .child(div().max_w(px(320.)).child(Input::new(input)))
            .children(hint.map(|(text, is_error)| {
                div()
                    .text_size(px(12.))
                    .text_color(if is_error { p.danger } else { p.muted })
                    .child(text)
            }))
    }
}

impl gpui::EventEmitter<SettingsSaved> for SettingsView {}

#[cfg(test)]
impl SettingsView {
    pub fn day_start_input(&self) -> Entity<InputState> {
        self.day_start.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problems = self.deps.problems.read(cx).clone();
        let p = palette(cx);
        let mono = cx.theme().mono_font_family.clone();
        let hotkey_hint = self.hotkey_hint(&problems);
        div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .max_w(px(720.))
                    .p_6()
                    .gap_5()
                    .child(view_header(
                        "Settings",
                        "Preferences and GitHub watch list",
                        None,
                        cx,
                    ))
                    .children(problems.settings.as_ref().map(|e| {
                        callout_banner(
                            format!(
                                "settings.toml was not used: {e}. Daymark is running on the \
                                 defaults. Saving here first copies your file to settings.toml.bak."
                            ),
                            p.danger,
                            cx,
                        )
                        .debug_selector(|| "settings-problem-banner".into())
                    }))
                    .children(problems.github.as_ref().map(|e| {
                        callout_banner(format!("GitHub is not connected: {e}"), p.warning, cx)
                    }))
                    .children(
                        problems
                            .logging
                            .as_ref()
                            .map(|e| callout_banner(format!("Logging is off: {e}"), p.muted, cx)),
                    )
                    .child(
                        v_flex()
                            .gap_3()
                            .child(section_header("General", None, cx))
                            .child(self.render_field(
                                "Day starts at (hour, 0-23)",
                                &self.day_start,
                                Some((
                                    "Tasks roll over to the new day at this hour.".into(),
                                    false,
                                )),
                                cx,
                            ))
                            .child(
                                Switch::new("autostart")
                                    .checked(self.autostart)
                                    .label("Start with Windows")
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.autostart = *checked;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(hairline(cx))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(section_header("Quick Capture", None, cx))
                            .child(self.render_field(
                                "Quick-capture hotkey",
                                &self.hotkey,
                                Some(hotkey_hint),
                                cx,
                            )),
                    )
                    .child(hairline(cx))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(section_header("GitHub", None, cx))
                            .child(self.render_field(
                                "GitHub poll interval (seconds, at least 60)",
                                &self.poll,
                                None,
                                cx,
                            ))
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child("Watched repositories"),
                                    )
                                    .child(
                                        div().font_family(mono).child(Textarea::new(&self.watched)),
                                    )
                                    .child(div().text_size(px(12.)).text_color(p.muted).child(
                                        "One per line: owner/name, optionally @branch and \
                                             : workflow files (for example acme/api@main: ci.yml).",
                                    )),
                            ),
                    )
                    .child(
                        h_flex().pt_1().gap_3().items_center().child(
                            Button::new("save-settings")
                                .label(if self.saving { "Saving..." } else { "Save" })
                                .primary()
                                .small()
                                .disabled(self.saving)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                    )
                    .children(self.notes.iter().map(|note| {
                        match note {
                            Note::Info(text) => div()
                                .text_size(px(13.))
                                .text_color(p.success)
                                .child(text.clone()),
                            Note::Error(text) => div()
                                .text_size(px(13.))
                                .text_color(p.danger)
                                .child(text.clone()),
                        }
                    })),
            )
    }
}

/// Copies the malformed file to `.bak` if asked, saves `new`, then applies it to the engine.
/// Returns where the backup went, if one was made.
fn persist(
    path: &std::path::Path,
    new: &Settings,
    back_up: bool,
    shared: &Arc<RwLock<Settings>>,
) -> Result<Option<PathBuf>, String> {
    let backup = if back_up {
        backup_settings(path).map_err(|e| {
            format!("Not saved: could not back up settings.toml to settings.toml.bak ({e})")
        })?
    } else {
        None
    };
    save_settings(path, new)
        .map_err(|e| format!("Not saved: could not write settings.toml ({e})"))?;
    *shared.write().unwrap_or_else(|e| e.into_inner()) = new.clone();
    Ok(backup)
}

/// The message for a hotkey that did not change.
fn hotkey_failure(wanted: &str, kept: &str, error: &str) -> String {
    if error == HOTKEY_BUSY && wanted == kept {
        "Hotkey not confirmed: the tray was busy. Close the tray menu and try again.".to_string()
    } else if error == HOTKEY_BUSY {
        format!(
            "Hotkey not confirmed: the tray was busy. It may still switch to {wanted} in a \
             moment, but {kept} stays saved. Close the tray menu and try again."
        )
    } else {
        format!("Hotkey not changed: {error}. {kept} stays saved.")
    }
}

#[cfg(test)]
mod tests {
    use daymark_core::SettingsError;
    use gpui::TestAppContext;
    use jiff::ToSpan;

    use super::*;
    use crate::settings_file::load_settings;
    use crate::ui::test_support::{draw, open, setup};

    fn set(input: &Entity<InputState>, value: &str, cx: &mut gpui::VisualTestContext) {
        let value = value.to_string();
        cx.update(|window, cx| input.update(cx, |i, cx| i.set_value(value, window, cx)));
    }

    #[test]
    fn watched_lines_round_trip() {
        let cases = [
            WatchedRepo {
                repo: "acme/api".into(),
                workflows: vec!["ci.yml".into(), "release.yml".into()],
                branch: Some("release/2.x".into()),
            },
            WatchedRepo {
                repo: "acme/web".into(),
                workflows: vec![],
                branch: None,
            },
            WatchedRepo {
                repo: "acme/cli".into(),
                workflows: vec!["build.yml".into()],
                branch: None,
            },
        ];
        for w in cases {
            assert_eq!(parse_watched(&format_watched(&w)).unwrap(), w);
        }
        assert!(parse_watched("acme/api@: ci.yml").is_err());
    }

    #[gpui::test]
    async fn save_after_malformed_load_backs_up_file(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "day_start_hour = = 3").unwrap();
        let loaded = load_settings(&path);
        assert!(matches!(loaded.error, Some(SettingsError::Parse(_))));

        let s = setup(cx, Some(path.clone()));
        let error = loaded.error.map(|e| e.to_string());
        s.deps.problems.update(cx, |p, _| p.settings = error);
        let deps = s.deps.clone();
        let (view, cx) = open(cx, move |window, cx| SettingsView::new(deps, window, cx));

        let day_start = view.read_with(cx, |v, _| v.day_start.clone());
        set(&day_start, "5", cx);
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();

        let bak = dir.path().join("settings.toml.bak");
        assert_eq!(std::fs::read(&bak).unwrap(), b"day_start_hour = = 3");
        let saved = load_settings(&path);
        assert_eq!(saved.error, None);
        assert_eq!(saved.settings.day_start_hour, 5);
        assert_eq!(s.deps.settings.read().unwrap().day_start_hour, 5);
        assert_eq!(
            s.deps.problems.read_with(cx, |p, _| p.settings.clone()),
            None
        );

        // A later save leaves the backup of the hand-edited file alone.
        set(&day_start, "6", cx);
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert_eq!(std::fs::read(&bak).unwrap(), b"day_start_hour = = 3");
        assert_eq!(load_settings(&path).settings.day_start_hour, 6);
    }

    #[gpui::test]
    async fn changing_day_start_applies_to_next_tick(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        let engine = s.deps.engine.clone();
        // 03:30 on day 2 is still day 1 under the default 04:00 start.
        s.clock
            .set("2026-03-03T03:30:00+03:30[Asia/Tehran]".parse().unwrap());
        let day1 = engine.today();
        let task = engine.add_task("Review PR", day1).unwrap();
        engine.tick().await.unwrap();
        assert_eq!(engine.tasks_on(day1).unwrap().len(), 1);

        let deps = s.deps.clone();
        let (view, cx) = open(cx, move |window, cx| SettingsView::new(deps, window, cx));
        let day_start = view.read_with(cx, |v, _| v.day_start.clone());
        set(&day_start, "3", cx);
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();

        let day2 = day1.checked_add(1.day()).unwrap();
        assert_eq!(engine.today(), day2);
        engine.tick().await.unwrap();
        let moved = engine.tasks_on(day2).unwrap();
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].id, moved[0].carried_over), (task.id, 1));
        assert!(s.hooks.hotkeys.borrow().is_empty(), "hotkey unchanged");
    }

    #[gpui::test]
    async fn failed_hotkey_is_not_saved(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        *s.hooks.hotkey_result.borrow_mut() = Some(HOTKEY_BUSY.to_string());
        let deps = s.deps.clone();
        let (view, cx) = open(cx, move |window, cx| SettingsView::new(deps, window, cx));
        let (hotkey, day_start) =
            view.read_with(cx, |v, _| (v.hotkey.clone(), v.day_start.clone()));
        set(&hotkey, "Ctrl+Alt+Shift+F12", cx);
        set(&day_start, "6", cx);
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();

        assert_eq!(*s.hooks.hotkeys.borrow(), ["Ctrl+Alt+Shift+F12"]);
        let saved = load_settings(&s.deps.settings_path).settings;
        assert_eq!(saved.hotkey, "Ctrl+Alt+Space");
        assert_eq!(saved.day_start_hour, 6, "the other fields are still saved");
        assert_eq!(s.deps.settings.read().unwrap().hotkey, "Ctrl+Alt+Space");
        assert_eq!(hotkey.read_with(cx, |i, _| i.value()), "Ctrl+Alt+Space");
        let notes = view.read_with(cx, |v, _| v.notes.clone());
        assert!(
            notes
                .iter()
                .any(|n| matches!(n, Note::Error(t) if t.contains("try again"))),
            "{notes:?}"
        );
        // The hint does not claim either combination is the active one.
        let (hint, _) = view.read_with(cx, |v, cx| v.hotkey_hint(v.deps.problems.read(cx)));
        assert!(!hint.starts_with("Active"), "{hint}");
        assert!(
            hint.contains("Ctrl+Alt+Space") && hint.contains("Ctrl+Alt+Shift+F12"),
            "{hint}"
        );

        // Saving the reset form while the tray is still busy keeps both as candidates.
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert_eq!(
            *s.hooks.hotkeys.borrow(),
            ["Ctrl+Alt+Shift+F12", "Ctrl+Alt+Space"]
        );
        let (hint, _) = view.read_with(cx, |v, cx| v.hotkey_hint(v.deps.problems.read(cx)));
        assert!(
            hint.contains("either Ctrl+Alt+Space or Ctrl+Alt+Shift+F12"),
            "{hint}"
        );

        // The next save asks again and settles it.
        *s.hooks.hotkey_result.borrow_mut() = None;
        set(&hotkey, "Ctrl+Alt+Shift+F12", cx);
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert_eq!(
            load_settings(&s.deps.settings_path).settings.hotkey,
            "Ctrl+Alt+Shift+F12"
        );
        let (hint, _) = view.read_with(cx, |v, cx| v.hotkey_hint(v.deps.problems.read(cx)));
        assert_eq!(hint, "Active: Ctrl+Alt+Shift+F12");
    }

    #[gpui::test]
    async fn saving_retries_a_hotkey_that_failed_at_startup(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        cx.update(|cx| {
            s.deps.problems.update(cx, |p, _| {
                p.hotkey = Some("Ctrl+Alt+Space is taken by another app".into())
            })
        });
        let deps = s.deps.clone();
        let (view, cx) = open(cx, move |window, cx| SettingsView::new(deps, window, cx));
        let (hint, is_error) = view.read_with(cx, |v, cx| v.hotkey_hint(v.deps.problems.read(cx)));
        assert!(hint.starts_with("Not active") && is_error, "{hint}");

        // Same combination: saving asks the shell again.
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert_eq!(*s.hooks.hotkeys.borrow(), ["Ctrl+Alt+Space"]);
        assert!(s.deps.problems.read_with(cx, |p, _| p.hotkey.is_none()));
        let (hint, _) = view.read_with(cx, |v, cx| v.hotkey_hint(v.deps.problems.read(cx)));
        assert_eq!(hint, "Active: Ctrl+Alt+Space");

        // Once it is registered, an unchanged hotkey is not asked for again.
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert_eq!(s.hooks.hotkeys.borrow().len(), 1);
    }

    #[gpui::test]
    async fn saving_github_settings_wakes_the_board(cx: &mut TestAppContext) {
        use std::future::Future as _;
        use std::task::{Context as TaskCx, Waker};
        let s = setup(cx, None);
        let woken = || {
            let wait = std::pin::pin!(s.deps.wake_board.notified());
            wait.poll(&mut TaskCx::from_waker(Waker::noop())).is_ready()
        };
        let deps = s.deps.clone();
        let (view, cx) = open(cx, move |window, cx| SettingsView::new(deps, window, cx));

        // Day start only: the board is left alone.
        let (day_start, poll) = view.read_with(cx, |v, _| (v.day_start.clone(), v.poll.clone()));
        set(&day_start, "6", cx);
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert!(!woken());

        set(&poll, "120", cx);
        cx.update(|window, cx| view.update(cx, |v, cx| v.save(window, cx)));
        cx.run_until_parked();
        assert!(woken());
    }

    #[gpui::test]
    async fn settings_renders_grouped_sections_and_problem_callouts(cx: &mut TestAppContext) {
        let s = setup(cx, None);
        cx.update(|cx| {
            s.deps
                .problems
                .update(cx, |p, _| p.settings = Some("bad toml".into()));
        });
        let deps = s.deps.clone();
        let (view, cx) = open(cx, move |window, cx| SettingsView::new(deps, window, cx));
        draw(cx);

        assert!(cx.debug_bounds("settings-problem-banner").is_some());
        let (hint, is_error) = view.read_with(cx, |v, cx| v.hotkey_hint(v.deps.problems.read(cx)));
        assert_eq!(hint, "Active: Ctrl+Alt+Space");
        assert!(!is_error);
    }
}
