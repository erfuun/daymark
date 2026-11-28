//! Daymark GitHub data source: trait, octocrab implementation and token discovery.
//!
//! The token comes from `gh auth token` and is held in memory only. Nothing here writes to GitHub.
#![warn(missing_docs)]

mod client;
mod error;
#[cfg(feature = "fake")]
mod fake;
mod graphql;
mod rest;
mod token;

use async_trait::async_trait;
use daymark_core::github::{MergedPr, PullRequest, RepoRef, WorkItem, WorkflowRun};
use jiff::Timestamp;

pub use client::GitHubClient;
pub use error::GhError;
#[cfg(feature = "fake")]
pub use fake::FakeGitHub;
pub use token::{discover_token, CommandRunner, SystemRunner, Token};

/// Everything the board needs from GitHub.
#[async_trait]
pub trait GitHubSource: Send + Sync {
    /// Open PRs awaiting the user's review and open items assigned to them, de-duplicated by
    /// repository and number (a review request wins over an assignment).
    async fn waiting_on_me(&self) -> Result<Vec<WorkItem>, GhError>;

    /// The user's own open pull requests with CI and review state.
    async fn my_open_prs(&self) -> Result<Vec<PullRequest>, GhError>;

    /// The user's pull requests merged at or after `since`.
    async fn merged_by_me_since(&self, since: Timestamp) -> Result<Vec<MergedPr>, GhError>;

    /// Recent runs of one workflow file, optionally on one branch.
    async fn workflow_runs(
        &self,
        repo: &RepoRef,
        workflow_file: &str,
        branch: Option<&str>,
        limit: u8,
    ) -> Result<Vec<WorkflowRun>, GhError>;
}
