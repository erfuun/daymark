//! GitHub domain types shared by the store, the GitHub client and the UI.

use std::fmt;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// A repository reference (`owner/name`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    /// Repository owner (user or organisation).
    pub owner: String,
    /// Repository name.
    pub name: String,
}

impl RepoRef {
    /// Parses `owner/name`, trimming white space around each part (so `" acme/api"` works).
    /// Returns `None` unless both parts are non-empty and there is exactly one slash.
    pub fn parse(s: &str) -> Option<RepoRef> {
        let (owner, name) = s.split_once('/')?;
        let (owner, name) = (owner.trim(), name.trim());
        if owner.is_empty() || name.is_empty() || name.contains('/') {
            return None;
        }
        Some(RepoRef {
            owner: owner.to_string(),
            name: name.to_string(),
        })
    }
}

impl fmt::Display for RepoRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// Kind of a work item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    /// A pull request.
    PullRequest,
    /// An issue.
    Issue,
}

/// Why an item is waiting on the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitReason {
    /// A review was requested from the user.
    ReviewRequested,
    /// The item is assigned to the user.
    Assigned,
}

/// An item waiting on the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItem {
    /// Pull request or issue.
    pub kind: ItemKind,
    /// Why it is waiting on the user.
    pub reason: WaitReason,
    /// Repository.
    pub repo: RepoRef,
    /// Issue or PR number.
    pub number: u64,
    /// Title.
    pub title: String,
    /// Web URL.
    pub url: String,
    /// Author login.
    pub author: String,
    /// Last update time.
    pub updated_at: Timestamp,
}

/// CI state of a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CiState {
    /// All checks passed.
    Passing,
    /// At least one check failed.
    Failing,
    /// Checks are still running.
    Running,
    /// No checks.
    None,
}

/// Review state of a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewState {
    /// Approved.
    Approved,
    /// Changes requested.
    ChangesRequested,
    /// Review pending.
    Pending,
    /// No review activity.
    None,
}

/// One of the user's own pull requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    /// Repository.
    pub repo: RepoRef,
    /// PR number.
    pub number: u64,
    /// Title.
    pub title: String,
    /// Web URL.
    pub url: String,
    /// Whether it is a draft.
    pub draft: bool,
    /// CI state.
    pub ci: CiState,
    /// Review state.
    pub review: ReviewState,
    /// Whether it can be merged cleanly, if known.
    pub mergeable: Option<bool>,
    /// Last update time.
    pub updated_at: Timestamp,
}

/// A pull request that was merged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedPr {
    /// Repository.
    pub repo: RepoRef,
    /// PR number.
    pub number: u64,
    /// Title.
    pub title: String,
    /// Web URL.
    pub url: String,
    /// When it was merged.
    pub merged_at: Timestamp,
}

/// Status of a workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunStatus {
    /// Waiting to start.
    Queued,
    /// Running.
    InProgress,
    /// Finished.
    Completed,
}

/// Conclusion of a completed workflow run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunConclusion {
    /// Succeeded.
    Success,
    /// Failed.
    Failure,
    /// Cancelled.
    Cancelled,
    /// Skipped.
    Skipped,
    /// Any other conclusion, verbatim.
    Other(String),
}

/// A GitHub Actions workflow run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRun {
    /// Run id.
    pub id: u64,
    /// Workflow name.
    pub workflow: String,
    /// Branch the run was on.
    pub branch: String,
    /// Run status.
    pub status: RunStatus,
    /// Conclusion, once completed.
    pub conclusion: Option<RunConclusion>,
    /// When the run was created.
    pub created_at: Timestamp,
    /// Web URL.
    pub url: String,
}

/// Recent runs of a watched deploy workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployStatus {
    /// Repository.
    pub repo: RepoRef,
    /// Workflow name.
    pub workflow: String,
    /// Recent runs, or a per-section error message.
    pub runs: Result<Vec<WorkflowRun>, String>,
}

/// Everything the board shows from GitHub at one moment.
///
/// Each `Err(String)` is a per-section error message shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSnapshot {
    /// Items waiting on the user.
    pub waiting: Result<Vec<WorkItem>, String>,
    /// The user's open pull requests.
    pub my_prs: Result<Vec<PullRequest>, String>,
    /// Watched deploy workflows.
    pub deploys: Vec<DeployStatus>,
    /// When this snapshot was fetched.
    pub fetched_at: Timestamp,
    /// Set while GitHub rate limiting is in effect.
    pub rate_limited_until: Option<Timestamp>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_ref_parse() {
        assert_eq!(RepoRef::parse("a/b").unwrap().to_string(), "a/b");
        assert!(RepoRef::parse("ab").is_none());
        assert!(RepoRef::parse("a/").is_none());
        assert!(RepoRef::parse("/b").is_none());
        assert!(RepoRef::parse("a/b/c").is_none());
    }

    #[test]
    fn repo_ref_parse_trims_owner_and_name() {
        let want = RepoRef {
            owner: "acme".into(),
            name: "api".into(),
        };
        for padded in [" acme/api", "acme/api ", "  acme / api	"] {
            assert_eq!(RepoRef::parse(padded).as_ref(), Some(&want), "{padded:?}");
        }
        for bad in [" /api", "acme/ ", " / ", "   "] {
            assert!(RepoRef::parse(bad).is_none(), "{bad:?}");
        }
    }
}
