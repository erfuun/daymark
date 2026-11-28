//! REST: workflow runs.

use daymark_core::github::{RepoRef, RunConclusion, RunStatus, WorkflowRun};
use jiff::Timestamp;
use serde::Deserialize;

use crate::GhError;

/// Percent-encodes everything except RFC 3986 unreserved characters.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Request path (with query string) for the runs of one workflow file.
pub(crate) fn runs_path(
    repo: &RepoRef,
    workflow_file: &str,
    branch: Option<&str>,
    limit: u8,
) -> String {
    let mut p = format!(
        "/repos/{}/{}/actions/workflows/{}/runs?per_page={limit}",
        encode(&repo.owner),
        encode(&repo.name),
        encode(workflow_file),
    );
    if let Some(b) = branch {
        p.push_str("&branch=");
        p.push_str(&encode(b));
    }
    p
}

#[derive(Debug, Deserialize)]
struct Runs {
    #[serde(default)]
    workflow_runs: Vec<Run>,
}

#[derive(Debug, Deserialize)]
struct Run {
    id: u64,
    name: Option<String>,
    head_branch: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    created_at: String,
    html_url: String,
}

/// Parses a workflow runs response. `fallback_name` is used when a run has no name.
pub(crate) fn parse_runs(body: &str, fallback_name: &str) -> Result<Vec<WorkflowRun>, GhError> {
    let runs: Runs = serde_json::from_str(body)
        .map_err(|e| GhError::Network(format!("unexpected response from GitHub ({e})")))?;
    Ok(runs
        .workflow_runs
        .into_iter()
        .filter_map(|r| {
            let created_at: Timestamp = r.created_at.parse().ok()?;
            Some(WorkflowRun {
                id: r.id,
                workflow: r.name.unwrap_or_else(|| fallback_name.to_string()),
                branch: r.head_branch.unwrap_or_default(),
                status: match r.status.as_deref() {
                    Some("completed") => RunStatus::Completed,
                    Some("in_progress") => RunStatus::InProgress,
                    _ => RunStatus::Queued,
                },
                conclusion: r.conclusion.map(|c| match c.as_str() {
                    "success" => RunConclusion::Success,
                    "failure" => RunConclusion::Failure,
                    "cancelled" => RunConclusion::Cancelled,
                    "skipped" => RunConclusion::Skipped,
                    _ => RunConclusion::Other(c),
                }),
                created_at,
                url: r.html_url,
            })
        })
        .collect())
}
