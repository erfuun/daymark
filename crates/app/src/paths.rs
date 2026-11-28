//! Where Daymark keeps its files.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Environment variable that moves every Daymark file under one folder (manual testing).
pub const DATA_DIR_ENV: &str = "DAYMARK_DATA_DIR";

/// The files and folders Daymark reads and writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// Folder holding the database and the settings file (`%APPDATA%\Daymark`).
    pub data_dir: PathBuf,
    /// The redb database.
    pub db: PathBuf,
    /// The TOML settings file.
    pub settings: PathBuf,
    /// Folder for the rolling log files (`%LOCALAPPDATA%\Daymark\logs`).
    pub logs: PathBuf,
}

impl AppPaths {
    /// The locations for the current user: [`DATA_DIR_ENV`] when it is set and not empty,
    /// otherwise the real folders.
    pub fn from_env() -> Result<AppPaths, String> {
        AppPaths::resolve(
            std::env::var_os(DATA_DIR_ENV),
            dirs::config_dir(),
            dirs::data_local_dir(),
        )
    }

    /// [`AppPaths::from_env`] with its inputs passed in: the `DAYMARK_DATA_DIR` value,
    /// `%APPDATA%` and `%LOCALAPPDATA%`.
    fn resolve(
        data_dir: Option<OsString>,
        config: Option<PathBuf>,
        local: Option<PathBuf>,
    ) -> Result<AppPaths, String> {
        if let Some(dir) = data_dir.filter(|d| !d.is_empty()) {
            // Settings, database and logs all under one folder, so a test run never touches
            // the real data.
            return Ok(AppPaths::under(Path::new(&dir)));
        }
        let config = config.ok_or("could not find %APPDATA%")?;
        let local = local.ok_or("could not find %LOCALAPPDATA%")?;
        let mut paths = AppPaths::under(&config.join("Daymark"));
        paths.logs = local.join("Daymark").join("logs");
        Ok(paths)
    }

    /// Everything under one folder (tests).
    pub fn under(root: &Path) -> AppPaths {
        AppPaths {
            data_dir: root.to_path_buf(),
            db: root.join("daymark.redb"),
            settings: root.join("settings.toml"),
            logs: root.join("logs"),
        }
    }

    /// Creates the data and log folders if they are missing.
    pub fn create_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.logs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_under_root() {
        let dir = tempfile::tempdir().unwrap();
        let p = AppPaths::under(dir.path());
        assert!(p.db.ends_with("daymark.redb"));
        assert!(p.db.starts_with(dir.path()));
        assert!(p.settings.ends_with("settings.toml"));
        assert!(p.logs.starts_with(dir.path()));
        assert_eq!(p.data_dir, dir.path());
    }

    #[test]
    fn data_dir_override_holds_everything() {
        let scratch = PathBuf::from(r"D:\scratch\daymark-test");
        let p = AppPaths::resolve(
            Some(scratch.clone().into_os_string()),
            Some(PathBuf::from(r"C:\Users\me\AppData\Roaming")),
            Some(PathBuf::from(r"C:\Users\me\AppData\Local")),
        )
        .unwrap();
        assert_eq!(
            p,
            AppPaths {
                data_dir: scratch.clone(),
                db: scratch.join("daymark.redb"),
                settings: scratch.join("settings.toml"),
                logs: scratch.join("logs"),
            }
        );
        // Needs neither real folder.
        assert_eq!(
            AppPaths::resolve(Some(scratch.clone().into_os_string()), None, None).unwrap(),
            p
        );
    }

    #[test]
    fn empty_data_dir_override_is_ignored() {
        let (config, local) = (
            PathBuf::from(r"C:\Users\me\AppData\Roaming"),
            PathBuf::from(r"C:\Users\me\AppData\Local"),
        );
        let p = AppPaths::resolve(
            Some(OsString::new()),
            Some(config.clone()),
            Some(local.clone()),
        )
        .unwrap();
        assert_eq!(p.data_dir, config.join("Daymark"));
        assert_eq!(p.logs, local.join("Daymark").join("logs"));
        assert!(AppPaths::resolve(None, None, Some(local)).is_err());
    }

    #[test]
    fn real_paths_follow_the_spec() {
        // The real folders, whatever DAYMARK_DATA_DIR says in the shell running the tests.
        let p = AppPaths::resolve(None, dirs::config_dir(), dirs::data_local_dir()).unwrap();
        assert!(p.data_dir.ends_with("Daymark"));
        assert_eq!(p.db, p.data_dir.join("daymark.redb"));
        assert_eq!(p.settings, p.data_dir.join("settings.toml"));
        assert!(p.logs.ends_with(Path::new("Daymark").join("logs")));
        assert_ne!(
            p.logs.parent(),
            Some(p.data_dir.as_path()),
            "logs live under LOCALAPPDATA"
        );
    }
}
