//! Error type for GitHub access. Messages are written for the UI and never contain the token.

use jiff::Timestamp;

/// Why a GitHub call failed.
///
/// Holds only strings and plain data (never source errors) so it is `Clone` and cheap to keep in
/// a board snapshot or a fake.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GhError {
    /// The `gh` CLI is not installed or not on `PATH`.
    #[error("The GitHub CLI (gh) was not found. Install it from https://cli.github.com and run `gh auth login`.")]
    GhMissing,
    /// `gh` has no usable login, or GitHub rejected the token.
    #[error("Not signed in to GitHub. Run `gh auth login` in a terminal.")]
    NotLoggedIn,
    /// GitHub rate limiting is in effect.
    #[error("{}", rate_limited_message(.reset_at))]
    RateLimited {
        /// When the limit resets, if GitHub said.
        reset_at: Option<Timestamp>,
    },
    /// The organisation requires SAML SSO authorisation for the token.
    #[error("{}", sso_message(.org))]
    SsoRequired {
        /// The organisation, if known.
        org: Option<String>,
    },
    /// The request could not be completed (connection, TLS, timeout, bad response).
    #[error("Could not reach GitHub: {0}")]
    Network(String),
    /// GitHub answered with an error.
    #[error("GitHub returned an error ({status}): {message}")]
    Api {
        /// HTTP status (200 for errors inside a GraphQL response body).
        status: u16,
        /// Message from GitHub.
        message: String,
    },
}

fn rate_limited_message(reset_at: &Option<Timestamp>) -> String {
    match reset_at {
        Some(t) => format!("GitHub rate limit reached. It resets at {t}."),
        None => "GitHub rate limit reached. Try again in a few minutes.".to_string(),
    }
}

fn sso_message(org: &Option<String>) -> String {
    match org {
        Some(o) => format!("The {o} organisation requires SSO authorisation. Run `gh auth refresh` and authorise the token for it."),
        None => "An organisation requires SSO authorisation. Run `gh auth refresh` and authorise the token for it.".to_string(),
    }
}
