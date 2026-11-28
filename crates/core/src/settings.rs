//! User settings, stored as TOML.

use serde::{Deserialize, Serialize};

use crate::github::RepoRef;
use crate::time::DayStart;

/// Minimum allowed poll interval, in seconds.
const MIN_POLL_SECS: u64 = 60;

/// Errors parsing or validating settings.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// The TOML could not be parsed.
    #[error("could not parse settings: {0}")]
    Parse(String),
    /// Day start hour is not in 0..=23.
    #[error("day_start_hour must be 0-23, got {0}")]
    DayStartOutOfRange(u8),
    /// Poll interval is below the 60 second minimum.
    #[error("poll_interval_secs must be at least 60, got {0}")]
    PollTooShort(u64),
    /// A watched repo is not of the form `owner/name`.
    #[error("watched repo must be `owner/name`, got `{0}`")]
    BadRepo(String),
}

/// A GitHub repository whose workflow runs are watched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedRepo {
    /// Repository as `owner/name`.
    pub repo: String,
    /// Workflow files to watch. Empty watches nothing: the board fetches runs only for the
    /// workflows listed here.
    #[serde(default)]
    pub workflows: Vec<String>,
    /// Branch to watch; `None` shows runs on every branch.
    #[serde(default)]
    pub branch: Option<String>,
}

/// Application settings. Missing fields fall back to their defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Hour (0..=23) at which a new app day starts.
    pub day_start_hour: u8,
    /// Global hotkey, e.g. `Ctrl+Alt+Space`.
    pub hotkey: String,
    /// GitHub poll interval in seconds (minimum 60).
    pub poll_interval_secs: u64,
    /// Whether to start with Windows.
    pub autostart: bool,
    /// Watched repositories.
    pub watched: Vec<WatchedRepo>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            day_start_hour: 4,
            hotkey: "Ctrl+Alt+Space".to_string(),
            poll_interval_secs: 180,
            autostart: true,
            watched: Vec::new(),
        }
    }
}

impl Settings {
    /// Parses and validates settings from TOML.
    pub fn from_toml(s: &str) -> Result<Settings, SettingsError> {
        let settings: Settings =
            toml::from_str(s).map_err(|e| SettingsError::Parse(e.to_string()))?;
        settings.validate()?;
        Ok(settings)
    }

    /// Serializes settings to TOML.
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("settings are always serializable")
    }

    /// The configured day start.
    ///
    /// Falls back to the default if the hour is out of range (only possible for
    /// settings built by hand, not parsed through [`Settings::from_toml`]).
    pub fn day_start(&self) -> DayStart {
        DayStart::new(self.day_start_hour).unwrap_or_default()
    }

    fn validate(&self) -> Result<(), SettingsError> {
        DayStart::new(self.day_start_hour)?;
        if self.poll_interval_secs < MIN_POLL_SECS {
            return Err(SettingsError::PollTooShort(self.poll_interval_secs));
        }
        for w in &self.watched {
            // The same rule the board uses, so a repo that validates is one it can watch.
            if RepoRef::parse(&w.repo).is_none() {
                return Err(SettingsError::BadRepo(w.repo.clone()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Settings {
        Settings {
            day_start_hour: 6,
            hotkey: "Ctrl+Shift+D".into(),
            poll_interval_secs: 300,
            autostart: false,
            watched: vec![
                WatchedRepo {
                    repo: "acme/api".into(),
                    workflows: vec!["ci.yml".into()],
                    branch: Some("main".into()),
                },
                WatchedRepo {
                    repo: "acme/web".into(),
                    workflows: vec![],
                    branch: None,
                },
            ],
        }
    }

    #[test]
    fn empty_toml_gives_defaults() {
        assert_eq!(Settings::from_toml("").unwrap(), Settings::default());
    }
    #[test]
    fn roundtrip() {
        let s = sample();
        assert_eq!(Settings::from_toml(&s.to_toml()).unwrap(), s);
    }
    #[test]
    fn rejects_bad_values() {
        assert!(matches!(
            Settings::from_toml("day_start_hour = 24"),
            Err(SettingsError::DayStartOutOfRange(24))
        ));
        assert!(matches!(
            Settings::from_toml("poll_interval_secs = 30"),
            Err(SettingsError::PollTooShort(30))
        ));
        assert!(matches!(
            Settings::from_toml("[[watched]]\nrepo = \"noslash\"\nworkflows = []"),
            Err(SettingsError::BadRepo(_))
        ));
    }
    #[test]
    fn malformed_repos_rejected() {
        for bad in ["/x", "x/", "a/b/c", " /x", "x/ ", "", "noslash"] {
            let toml = format!(
                "[[watched]]
repo = \"{bad}\"
workflows = []"
            );
            assert!(
                matches!(Settings::from_toml(&toml), Err(SettingsError::BadRepo(_))),
                "{bad:?} should be rejected"
            );
        }
    }
    #[test]
    fn padded_repo_is_accepted() {
        let toml = "[[watched]]
repo = \" acme/api \"
workflows = [\"ci.yml\"]";
        let s = Settings::from_toml(toml).unwrap();
        let repo = RepoRef::parse(&s.watched[0].repo).unwrap();
        assert_eq!(repo.to_string(), "acme/api");
    }
    #[test]
    fn garbage_is_parse_error() {
        assert!(matches!(
            Settings::from_toml("= ="),
            Err(SettingsError::Parse(_))
        ));
    }
    #[test]
    fn default_day_start_is_four() {
        assert_eq!(Settings::default().day_start(), DayStart::default());
    }
}
