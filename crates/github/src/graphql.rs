//! GraphQL search: request body, response structs and mapping into core types.

use daymark_core::github::{
    CiState, ItemKind, MergedPr, PullRequest, RepoRef, ReviewState, WaitReason, WorkItem,
};
use jiff::Timestamp;
use serde::Deserialize;

use crate::GhError;

/// The one query used for every PR and issue search.
pub(crate) const SEARCH_QUERY: &str = include_str!("graphql/search.graphql");

/// Page size for searches. One page is enough for a personal board.
pub(crate) const PAGE_SIZE: u32 = 50;

/// JSON body for a search request.
pub(crate) fn request_body(search: &str) -> serde_json::Value {
    serde_json::json!({
        "query": SEARCH_QUERY,
        "variables": { "q": search, "first": PAGE_SIZE },
    })
}

#[derive(Debug, Deserialize)]
struct Envelope {
    data: Option<Data>,
    #[serde(default)]
    errors: Vec<GqlError>,
}

#[derive(Debug, Deserialize)]
struct GqlError {
    #[serde(rename = "type")]
    kind: Option<String>,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Data {
    search: Search,
}

#[derive(Debug, Deserialize)]
struct Search {
    #[serde(default)]
    nodes: Vec<Option<Node>>,
}

/// One search hit (pull request or issue). Fields absent for the other kind stay `None`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Node {
    #[serde(rename = "__typename")]
    typename: String,
    number: Option<u64>,
    title: Option<String>,
    url: Option<String>,
    updated_at: Option<String>,
    author: Option<Author>,
    repository: Option<Repository>,
    is_draft: Option<bool>,
    review_decision: Option<String>,
    mergeable: Option<String>,
    merged_at: Option<String>,
    commits: Option<Commits>,
}

#[derive(Debug, Deserialize)]
struct Author {
    login: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    name_with_owner: String,
}

#[derive(Debug, Deserialize)]
struct Commits {
    #[serde(default)]
    nodes: Vec<CommitNode>,
}

#[derive(Debug, Deserialize)]
struct CommitNode {
    commit: Commit,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Debug, Deserialize)]
struct Rollup {
    state: String,
}

/// Parses a GraphQL response body. `errors[]` is inspected first, on every response including
/// HTTP 200. `reset_at` is the rate limit reset from the response headers, if any.
pub(crate) fn parse_response(
    body: &str,
    reset_at: Option<Timestamp>,
) -> Result<Vec<Node>, GhError> {
    let env: Envelope = serde_json::from_str(body)
        .map_err(|e| GhError::Network(format!("unexpected response from GitHub ({e})")))?;
    if !env.errors.is_empty() {
        return Err(map_errors(&env.errors, reset_at));
    }
    let data = env.data.ok_or_else(|| GhError::Api {
        status: 200,
        message: "GitHub returned no data".to_string(),
    })?;
    Ok(data.search.nodes.into_iter().flatten().collect())
}

fn map_errors(errors: &[GqlError], reset_at: Option<Timestamp>) -> GhError {
    if errors
        .iter()
        .any(|e| e.kind.as_deref() == Some("RATE_LIMITED"))
    {
        return GhError::RateLimited { reset_at };
    }
    let sso = |e: &&GqlError| {
        e.kind.as_deref() == Some("FORBIDDEN")
            && e.message
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains("saml"))
    };
    if errors.iter().any(|e| sso(&e)) {
        return GhError::SsoRequired { org: None };
    }
    let message = errors
        .iter()
        .filter_map(|e| e.message.as_deref())
        .collect::<Vec<_>>()
        .join("; ");
    GhError::Api {
        status: 200,
        message: if message.is_empty() {
            "GraphQL error".to_string()
        } else {
            message
        },
    }
}

impl Node {
    fn repo(&self) -> Option<RepoRef> {
        RepoRef::parse(&self.repository.as_ref()?.name_with_owner)
    }

    fn timestamp(s: &Option<String>) -> Option<Timestamp> {
        s.as_deref()?.parse().ok()
    }

    fn is_pr(&self) -> bool {
        self.typename == "PullRequest"
    }

    /// Maps to a waiting item with the given reason.
    pub(crate) fn to_work_item(&self, reason: WaitReason) -> Option<WorkItem> {
        let kind = match self.typename.as_str() {
            "PullRequest" => ItemKind::PullRequest,
            "Issue" => ItemKind::Issue,
            _ => return None,
        };
        Some(WorkItem {
            kind,
            reason,
            repo: self.repo()?,
            number: self.number?,
            title: self.title.clone()?,
            url: self.url.clone()?,
            author: self
                .author
                .as_ref()
                .map_or_else(|| "ghost".to_string(), |a| a.login.clone()),
            updated_at: Self::timestamp(&self.updated_at)?,
        })
    }

    /// Maps to one of the user's own pull requests.
    pub(crate) fn to_pull_request(&self) -> Option<PullRequest> {
        if !self.is_pr() {
            return None;
        }
        let rollup = self
            .commits
            .as_ref()
            .and_then(|c| c.nodes.first())
            .and_then(|n| n.commit.status_check_rollup.as_ref())
            .map(|r| r.state.as_str());
        Some(PullRequest {
            repo: self.repo()?,
            number: self.number?,
            title: self.title.clone()?,
            url: self.url.clone()?,
            draft: self.is_draft.unwrap_or(false),
            ci: ci_state(rollup),
            review: review_state(self.review_decision.as_deref()),
            mergeable: mergeable(self.mergeable.as_deref()),
            updated_at: Self::timestamp(&self.updated_at)?,
        })
    }

    /// Maps to a merged pull request; `None` when it has no merge time.
    pub(crate) fn to_merged(&self) -> Option<MergedPr> {
        if !self.is_pr() {
            return None;
        }
        Some(MergedPr {
            repo: self.repo()?,
            number: self.number?,
            title: self.title.clone()?,
            url: self.url.clone()?,
            merged_at: Self::timestamp(&self.merged_at)?,
        })
    }
}

fn ci_state(rollup: Option<&str>) -> CiState {
    match rollup {
        Some("SUCCESS") => CiState::Passing,
        Some("FAILURE" | "ERROR") => CiState::Failing,
        Some("PENDING" | "EXPECTED") => CiState::Running,
        _ => CiState::None,
    }
}

fn review_state(decision: Option<&str>) -> ReviewState {
    match decision {
        Some("APPROVED") => ReviewState::Approved,
        Some("CHANGES_REQUESTED") => ReviewState::ChangesRequested,
        Some("REVIEW_REQUIRED") => ReviewState::Pending,
        _ => ReviewState::None,
    }
}

fn mergeable(m: Option<&str>) -> Option<bool> {
    match m {
        Some("MERGEABLE") => Some(true),
        Some("CONFLICTING") => Some(false),
        _ => None,
    }
}
