//! Where Daymark keeps its files.

use std::path::{Path, PathBuf};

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
    /// The real locations for the current user.
    pub fn from_env() -> Result<AppPaths, String> {
        let config = dirs::config_dir().ok_or("could not find %APPDATA%")?;
        let local = dirs::data_local_dir().ok_or("could not find %LOCALAPPDATA%")?;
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
    fn real_paths_follow_the_spec() {
        let p = AppPaths::from_env().unwrap();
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
