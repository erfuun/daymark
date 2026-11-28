//! Start with Windows: the `Daymark Desktop` value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//!
//! Only that value is managed. `Explorer\StartupApproved\Run`, where Task Manager records
//! "Disabled", is never touched, so a user's Task Manager choice survives every launch.

use windows_registry::CURRENT_USER;

use crate::settings_file::LoadedSettings;

/// The registry value name.
const ENTRY_NAME: &str = "Daymark Desktop";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Passed by the Run entry, so a launch at login starts in the tray.
pub const AUTOSTART_ARG: &str = "--autostart";
/// `HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)`: the key or value does not exist.
const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;

/// What to do with the Run value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// Leave it as it is.
    Keep,
    /// Write the expected command.
    Write,
    /// Remove the value.
    Delete,
}

/// Decides what to do given the current Run value, the command it should hold and the setting.
fn autostart_action(current: Option<&str>, expected: &str, enabled: bool) -> Action {
    match (enabled, current) {
        (true, Some(cmd)) if cmd == expected => Action::Keep,
        (true, _) => Action::Write,
        (false, Some(_)) => Action::Delete,
        (false, None) => Action::Keep,
    }
}

/// The command stored in the Run key: the quoted exe path (a path with spaces would not start
/// unquoted) and [`AUTOSTART_ARG`].
fn run_command(exe: &std::path::Path) -> String {
    format!("\"{}\" {AUTOSTART_ARG}", exe.display())
}

/// Whether this process was started by the Run entry at login.
pub fn launched_at_login(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().skip(1).any(|a| a == AUTOSTART_ARG)
}

/// What startup does with the Run value: `Some(enabled)` to apply the setting, `None` to leave
/// the registry alone.
///
/// Debug builds never touch it. Neither does a start whose settings file could not be used:
/// the settings in effect are then the defaults (`autostart = true`), not the user's choice,
/// so applying them could silently turn Start with Windows back on.
pub fn startup_autostart(loaded: &LoadedSettings, release: bool) -> Option<bool> {
    (release && loaded.error.is_none()).then_some(loaded.settings.autostart)
}

/// Adds, updates or removes the Run value for the running executable. Writes only when the
/// value is missing or holds another command.
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("could not find daymark.exe: {e}"))?;
    let expected = run_command(&exe);
    let current = match CURRENT_USER
        .open(RUN_KEY)
        .and_then(|k| k.get_string(ENTRY_NAME))
    {
        Ok(cmd) => Some(cmd),
        Err(e) if e.code().0 == NOT_FOUND => None,
        Err(e) => return Err(format!("autostart: could not read the Run key: {e}")),
    };
    match autostart_action(current.as_deref(), &expected, enabled) {
        Action::Keep => Ok(()),
        Action::Write => CURRENT_USER
            .create(RUN_KEY)
            .and_then(|k| k.set_string(ENTRY_NAME, &expected))
            .map_err(|e| format!("autostart: could not write the Run key: {e}")),
        Action::Delete => match CURRENT_USER
            .options()
            .write()
            .open(RUN_KEY)
            .and_then(|k| k.remove_value(ENTRY_NAME))
        {
            Err(e) if e.code().0 != NOT_FOUND => {
                Err(format!("autostart: could not remove the Run value: {e}"))
            }
            _ => Ok(()),
        },
    }
}

#[cfg(test)]
mod tests {
    use daymark_core::{Settings, SettingsError};

    use super::*;

    const CMD: &str = r#""C:\Daymark\daymark.exe" --autostart"#;

    #[test]
    fn run_command_quotes_the_path_and_adds_the_flag() {
        let exe = std::path::Path::new(r"C:\Program Files\Daymark\daymark.exe");
        assert_eq!(
            run_command(exe),
            r#""C:\Program Files\Daymark\daymark.exe" --autostart"#
        );
    }

    #[test]
    fn enabled_writes_only_when_missing_or_different() {
        assert_eq!(autostart_action(None, CMD, true), Action::Write);
        assert_eq!(autostart_action(Some(CMD), CMD, true), Action::Keep);
        assert_eq!(
            autostart_action(Some(r#""C:\old\daymark.exe""#), CMD, true),
            Action::Write
        );
    }

    #[test]
    fn disabled_deletes_only_when_present() {
        assert_eq!(autostart_action(Some(CMD), CMD, false), Action::Delete);
        assert_eq!(autostart_action(Some("other"), CMD, false), Action::Delete);
        assert_eq!(autostart_action(None, CMD, false), Action::Keep);
    }

    fn loaded(autostart: bool, error: Option<SettingsError>) -> LoadedSettings {
        LoadedSettings {
            settings: Settings {
                autostart,
                ..Settings::default()
            },
            error,
        }
    }

    #[test]
    fn startup_applies_the_setting_in_release_only() {
        assert_eq!(startup_autostart(&loaded(true, None), true), Some(true));
        assert_eq!(startup_autostart(&loaded(false, None), true), Some(false));
        assert_eq!(startup_autostart(&loaded(true, None), false), None);
        assert_eq!(startup_autostart(&loaded(false, None), false), None);
    }

    #[test]
    fn startup_leaves_the_run_value_alone_when_settings_failed_to_load() {
        let bad = SettingsError::Parse("expected `=`".into());
        // The defaults stand in for the file and say autostart = true: not the user's choice.
        assert_eq!(
            startup_autostart(&loaded(true, Some(bad.clone())), true),
            None
        );
        assert_eq!(startup_autostart(&loaded(true, Some(bad)), false), None);
    }

    #[test]
    fn login_flag_is_detected_after_the_program_name() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(launched_at_login(args(&["daymark.exe", "--autostart"])));
        assert!(!launched_at_login(args(&["daymark.exe"])));
        assert!(!launched_at_login(args(&["--autostart"])));
        assert!(!launched_at_login(args(&["daymark.exe", "--autostart-x"])));
    }
}
