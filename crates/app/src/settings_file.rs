//! Loading and saving `settings.toml`.
//!
//! A bad file is never overwritten: the app runs on defaults and reports the error, so the
//! user's hand edits survive until they fix them or save from the Settings view.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use daymark_core::{Settings, SettingsError};

/// Settings as loaded at startup, plus what went wrong, if anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSettings {
    /// The settings in effect (defaults when the file was bad).
    pub settings: Settings,
    /// Why the file was not used, for the Settings view.
    pub error: Option<SettingsError>,
}

/// Loads settings from `path`. A missing file is created with the defaults.
pub fn load_settings(path: &Path) -> LoadedSettings {
    let defaults = |error| LoadedSettings {
        settings: Settings::default(),
        error,
    };
    match std::fs::read_to_string(path) {
        Ok(text) => match Settings::from_toml(&text) {
            Ok(settings) => LoadedSettings {
                settings,
                error: None,
            },
            Err(e) => {
                tracing::warn!("settings file not used: {e}");
                defaults(Some(e))
            }
        },
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if let Err(e) = save_settings(path, &Settings::default()) {
                tracing::warn!("could not write default settings: {e}");
            }
            defaults(None)
        }
        Err(e) => {
            tracing::warn!("could not read the settings file: {e}");
            // SettingsError has no I/O variant; the message says what happened.
            defaults(Some(SettingsError::Parse(format!(
                "could not read the settings file: {e}"
            ))))
        }
    }
}

/// `settings.toml.bak` beside `path`.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut bak = path.as_os_str().to_owned();
    bak.push(".bak");
    PathBuf::from(bak)
}

/// Copies the file at `path` to [`backup_path`], replacing an older backup. Returns the backup's
/// path, or `None` when there is no file to back up.
pub fn backup_settings(path: &Path) -> std::io::Result<Option<PathBuf>> {
    let bak = backup_path(path);
    match std::fs::copy(path, &bak) {
        Ok(_) => Ok(Some(bak)),
        Err(e) if e.kind() == ErrorKind::NotFound && !path.exists() => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `s` to `path` atomically: a temp file beside it, then a rename.
pub fn save_settings(path: &Path, s: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(s.to_toml().as_bytes())?;
        file.sync_all()
    })();
    // On Windows, rename replaces an existing file (MoveFileExW with REPLACE_EXISTING).
    let result = written.and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_writes_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("settings.toml");
        let loaded = load_settings(&path);
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(loaded.error, None);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(Settings::from_toml(&text).unwrap(), Settings::default());
    }

    #[test]
    fn malformed_settings_keep_file_and_use_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "day_start_hour = = 3").unwrap();
        let loaded = load_settings(&path);
        assert_eq!(loaded.settings, Settings::default());
        assert!(matches!(loaded.error, Some(SettingsError::Parse(_))));
        assert_eq!(std::fs::read(&path).unwrap(), b"day_start_hour = = 3");
    }

    #[test]
    fn invalid_value_reports_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "poll_interval_secs = 5").unwrap();
        let loaded = load_settings(&path);
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(loaded.error, Some(SettingsError::PollTooShort(5)));
        assert_eq!(std::fs::read(&path).unwrap(), b"poll_interval_secs = 5");
    }

    #[test]
    fn backup_copies_the_file_and_skips_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        assert_eq!(backup_settings(&path).unwrap(), None);
        std::fs::write(&path, "hand = = edit").unwrap();
        let bak = backup_settings(&path).unwrap().unwrap();
        assert_eq!(bak, dir.path().join("settings.toml.bak"));
        assert_eq!(std::fs::read(&bak).unwrap(), b"hand = = edit");
        assert_eq!(std::fs::read(&path).unwrap(), b"hand = = edit");
    }

    #[test]
    fn save_is_atomic_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "old contents").unwrap();
        let s = Settings {
            day_start_hour: 6,
            hotkey: "Ctrl+Shift+D".into(),
            poll_interval_secs: 300,
            autostart: false,
            watched: Vec::new(),
        };
        save_settings(&path, &s).unwrap();
        let loaded = load_settings(&path);
        assert_eq!(loaded.settings, s);
        assert_eq!(loaded.error, None);
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("settings.toml")]);
    }
}
