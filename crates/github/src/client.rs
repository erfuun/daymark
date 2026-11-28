//! [`GitHubClient`]: the octocrab-backed [`GitHubSource`].
//!
//! Requests go through octocrab's raw `_post`/`_get` so that the HTTP status and rate limit
//! headers stay visible (the typed `graphql`/`get` helpers hide both). Octocrab's own retry layer
//! is not compiled in; the only retry is the single 401 re-authentication below.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use daymark_core::github::{MergedPr, PullRequest, RepoRef, WaitReason, WorkItem, WorkflowRun};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use octocrab::Octocrab;

use crate::graphql::{self, Node};
use crate::rest;
use crate::token::{discover_token, CommandRunner, Token};
use crate::{GhError, GitHubSource};

/// What a request asks for.
enum Req<'a> {
    Graphql(serde_json::Value),
    Get(&'a str),
}

/// The parts of an HTTP response the client cares about.
struct Raw {
    status: u16,
    reset: Option<i64>,
    retry_after: Option<i64>,
    remaining_zero: bool,
    sso_header: bool,
    body: String,
}

impl Raw {
    fn reset_at(&self) -> Option<Timestamp> {
        // `retry-after` is the more specific signal (secondary limits, 429), so it wins.
        if let Some(secs) = self.retry_after {
            return Timestamp::now()
                .checked_add(jiff::SignedDuration::from_secs(secs))
                .ok();
        }
        Timestamp::from_second(self.reset?).ok()
    }

    fn message(&self) -> String {
        let from_json = serde_json::from_str::<serde_json::Value>(&self.body)
            .ok()
            .and_then(|v| v.get("message")?.as_str().map(str::to_string));
        let msg = from_json.unwrap_or_else(|| self.body.trim().to_string());
        let msg: String = msg.chars().take(200).collect();
        if msg.is_empty() {
            "no details".to_string()
        } else {
            msg
        }
    }

    /// Maps a non-2xx response (other than 401, handled by the caller) to an error.
    fn to_error(&self) -> GhError {
        let lower = self.body.to_ascii_lowercase();
        match self.status {
            429 => GhError::RateLimited {
                reset_at: self.reset_at(),
            },
            // GitHub reports rate limits as 403 as well as 429. Primary limit: remaining == 0.
            // Secondary (abuse) limit: a `retry-after` header and/or a "secondary rate limit"
            // message, usually with requests still remaining. Any other 403 stays an Api error.
            403 if self.remaining_zero
                || self.retry_after.is_some()
                || lower.contains("rate limit") =>
            {
                GhError::RateLimited {
                    reset_at: self.reset_at(),
                }
            }
            403 if self.sso_header || lower.contains("saml") => GhError::SsoRequired { org: None },
            status => GhError::Api {
                status,
                message: self.message(),
            },
        }
    }
}

fn header_i64(h: &http_headers::Headers, name: &str) -> Option<i64> {
    h.get(name)?.parse().ok()
}

/// Minimal view over response headers (keeps the `http` crate out of this crate's API).
mod http_headers {
    pub(super) struct Headers(pub(super) Vec<(String, String)>);

    impl Headers {
        pub(super) fn get(&self, name: &str) -> Option<&str> {
            self.0
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }
}

/// GitHub client that reuses the user's `gh` login.
pub struct GitHubClient {
    runner: Arc<dyn CommandRunner>,
    base_url: Option<String>,
    octo: Mutex<Octocrab>,
}

impl std::fmt::Debug for GitHubClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubClient")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl GitHubClient {
    /// Discovers the token through `runner` and builds a client. `base_url` overrides
    /// `https://api.github.com` (used by tests). Must be called inside a tokio runtime.
    pub fn new(runner: Arc<dyn CommandRunner>, base_url: Option<String>) -> Result<Self, GhError> {
        let token = discover_token(&*runner)?;
        let octo = build_octocrab(&token, base_url.as_deref())?;
        Ok(GitHubClient {
            runner,
            base_url,
            octo: Mutex::new(octo),
        })
    }

    fn current(&self) -> Octocrab {
        self.octo.lock().expect("octocrab lock").clone()
    }

    /// Re-runs token discovery off the async threads and swaps in a fresh octocrab instance.
    async fn reauthenticate(&self) -> Result<(), GhError> {
        let runner = Arc::clone(&self.runner);
        let token = tokio::task::spawn_blocking(move || discover_token(&*runner))
            .await
            .map_err(|_| GhError::Network("token lookup was interrupted".to_string()))??;
        let fresh = build_octocrab(&token, self.base_url.as_deref())?;
        *self.octo.lock().expect("octocrab lock") = fresh;
        Ok(())
    }

    async fn once(&self, req: &Req<'_>) -> Result<Raw, GhError> {
        let octo = self.current();
        let response = match req {
            Req::Graphql(body) => octo._post("/graphql", Some(body)).await,
            Req::Get(path) => octo._get(*path).await,
        }
        .map_err(|e| network_error(&e))?;
        let status = response.status().as_u16();
        let headers = http_headers::Headers(
            response
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
                .collect(),
        );
        let body = octo
            .body_to_string(response)
            .await
            .map_err(|e| network_error(&e))?;
        Ok(Raw {
            status,
            reset: header_i64(&headers, "x-ratelimit-reset"),
            retry_after: header_i64(&headers, "retry-after"),
            remaining_zero: headers.get("x-ratelimit-remaining") == Some("0"),
            sso_header: headers.get("x-github-sso").is_some(),
            body,
        })
    }

    /// Sends a request. On 401 the token is rediscovered once and the request retried once; a
    /// second 401 is [`GhError::NotLoggedIn`]. Non-2xx statuses become errors.
    async fn send(&self, req: Req<'_>) -> Result<Raw, GhError> {
        let mut raw = self.once(&req).await?;
        if raw.status == 401 {
            self.reauthenticate().await?;
            raw = self.once(&req).await?;
            if raw.status == 401 {
                return Err(GhError::NotLoggedIn);
            }
        }
        if !(200..300).contains(&raw.status) {
            return Err(raw.to_error());
        }
        Ok(raw)
    }

    async fn search(&self, query: &str) -> Result<Vec<Node>, GhError> {
        let raw = self
            .send(Req::Graphql(graphql::request_body(query)))
            .await?;
        graphql::parse_response(&raw.body, raw.reset_at())
    }
}

fn build_octocrab(token: &Token, base_url: Option<&str>) -> Result<Octocrab, GhError> {
    let mut builder = Octocrab::builder()
        .personal_token(token.secret())
        .set_connect_timeout(Some(Duration::from_secs(10)))
        .set_read_timeout(Some(Duration::from_secs(30)));
    if let Some(url) = base_url {
        builder = builder
            .base_uri(url)
            .map_err(|_| GhError::Network("invalid GitHub base URL".to_string()))?;
    }
    builder.build().map_err(|e| {
        GhError::Network(format!(
            "could not build the GitHub client ({})",
            first_line(&e.to_string())
        ))
    })
}

fn network_error(e: &octocrab::Error) -> GhError {
    GhError::Network(first_line(&e.to_string()))
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_string()
}

#[async_trait]
impl GitHubSource for GitHubClient {
    async fn waiting_on_me(&self) -> Result<Vec<WorkItem>, GhError> {
        let requested = self.search("is:open user-review-requested:@me").await?;
        let assigned = self.search("is:open assignee:@me").await?;
        let mut seen: HashSet<(RepoRef, u64)> = HashSet::new();
        let mut items = Vec::new();
        // Review requests first so they win over assignments for the same item.
        for (nodes, reason) in [
            (requested, WaitReason::ReviewRequested),
            (assigned, WaitReason::Assigned),
        ] {
            for item in nodes.iter().filter_map(|n| n.to_work_item(reason)) {
                if seen.insert((item.repo.clone(), item.number)) {
                    items.push(item);
                }
            }
        }
        Ok(items)
    }

    async fn my_open_prs(&self) -> Result<Vec<PullRequest>, GhError> {
        let nodes = self.search("is:open is:pr author:@me").await?;
        Ok(nodes.iter().filter_map(Node::to_pull_request).collect())
    }

    async fn merged_by_me_since(&self, since: Timestamp) -> Result<Vec<MergedPr>, GhError> {
        let date = since.to_zoned_datetime(TimeZone::UTC).date();
        let nodes = self
            .search(&format!("is:pr is:merged author:@me merged:>={date}"))
            .await?;
        Ok(nodes
            .iter()
            .filter_map(Node::to_merged)
            .filter(|m| m.merged_at >= since)
            .collect())
    }

    async fn workflow_runs(
        &self,
        repo: &RepoRef,
        workflow_file: &str,
        branch: Option<&str>,
        limit: u8,
    ) -> Result<Vec<WorkflowRun>, GhError> {
        let path = rest::runs_path(repo, workflow_file, branch, limit);
        let raw = self.send(Req::Get(&path)).await?;
        rest::parse_runs(&raw.body, workflow_file)
    }
}
