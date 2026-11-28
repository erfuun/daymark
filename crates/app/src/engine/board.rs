//! GitHub board refresh with caching and rate-limit backoff.

use std::time::Duration;

use daymark_core::github::{DeployStatus, RepoRef, WorkflowRun};
use daymark_core::BoardSnapshot;
use daymark_github::GhError;
use daymark_store::StoreError;
use jiff::{SignedDuration, Timestamp};

use super::Engine;

/// Runs fetched per watched workflow.
const RUNS_LIMIT: u8 = 5;
/// Backoff when GitHub rate-limits us without saying when the limit resets.
const DEFAULT_BACKOFF: SignedDuration = SignedDuration::from_secs(60);

/// Longest the poll timer is held back, whatever reset time GitHub claims.
const MAX_BACKOFF: Duration = Duration::from_secs(3600);

type Runs = Result<Vec<WorkflowRun>, GhError>;

impl Engine {
    /// Refreshes the board from GitHub and caches it.
    ///
    /// The three sections (waiting, my PRs, deploys) are fetched concurrently and fail
    /// independently. If every section failed, the cache is left alone and the cached snapshot
    /// (or, with no cache, the failed one) is returned.
    ///
    /// While a rate limit from an earlier refresh is still in force, it makes no GitHub call at
    /// all, whoever asks (the poll timer, a settings save, the Refresh button): it returns the
    /// cached snapshot with `rate_limited_until` set to the reset time.
    pub async fn refresh_board(&self) -> Result<BoardSnapshot, StoreError> {
        let now = self.clock.now().timestamp();
        let backoff = *self.backoff_until.lock().expect("backoff lock");
        if let Some(until) = backoff.filter(|until| *until > now) {
            tracing::info!("board refresh skipped: GitHub asked us to wait");
            let mut shown = match self.store.board()? {
                Some(cached) => cached,
                None => {
                    let msg = GhError::RateLimited {
                        reset_at: Some(until),
                    }
                    .to_string();
                    BoardSnapshot {
                        waiting: Err(msg.clone()),
                        my_prs: Err(msg),
                        deploys: Vec::new(),
                        fetched_at: now,
                        rate_limited_until: None,
                    }
                }
            };
            shown.rate_limited_until = Some(until);
            return Ok(shown);
        }
        let watched = self.settings.read().expect("settings lock").watched.clone();
        let mut errors: Vec<GhError> = Vec::new();

        let snapshot = match self.github() {
            None => {
                let msg = "GitHub is not connected. Run `gh auth login`, then choose Try again on the Board.";
                BoardSnapshot {
                    waiting: Err(msg.to_string()),
                    my_prs: Err(msg.to_string()),
                    deploys: Vec::new(),
                    fetched_at: now,
                    rate_limited_until: None,
                }
            }
            Some(gh) => {
                let deploys = async {
                    // Sequential: a handful of workflows at most.
                    let mut out: Vec<(RepoRef, String, Runs)> = Vec::new();
                    for w in &watched {
                        let Some(repo) = RepoRef::parse(&w.repo) else {
                            continue;
                        };
                        for wf in &w.workflows {
                            let runs = gh
                                .workflow_runs(&repo, wf, w.branch.as_deref(), RUNS_LIMIT)
                                .await;
                            out.push((repo.clone(), wf.clone(), runs));
                        }
                    }
                    out
                };
                let (waiting, my_prs, deploys) =
                    tokio::join!(gh.waiting_on_me(), gh.my_open_prs(), deploys);
                let waiting = section(waiting, &mut errors);
                let my_prs = section(my_prs, &mut errors);
                let deploys = deploys
                    .into_iter()
                    .map(|(repo, workflow, runs)| DeployStatus {
                        repo,
                        workflow,
                        runs: section(runs, &mut errors),
                    })
                    .collect();
                BoardSnapshot {
                    waiting,
                    my_prs,
                    deploys,
                    fetched_at: now,
                    rate_limited_until: None,
                }
            }
        };

        let until = rate_limited_until(&errors, now);
        let mut snapshot = snapshot;
        snapshot.rate_limited_until = until;

        let all_failed = snapshot.waiting.is_err()
            && snapshot.my_prs.is_err()
            && snapshot.deploys.iter().all(|d| d.runs.is_err());
        {
            // A refresh that got nothing back for another reason must not wipe a backoff.
            let mut backoff = self.backoff_until.lock().expect("backoff lock");
            if !all_failed || until.is_some() {
                *backoff = until;
            }
        }
        if all_failed {
            // Show the current backoff on the returned copy only; the cache stays untouched.
            let mut shown = self.store.board()?.unwrap_or(snapshot);
            shown.rate_limited_until = *self.backoff_until.lock().expect("backoff lock");
            return Ok(shown);
        }
        self.store.put_board(&snapshot)?;
        Ok(snapshot)
    }

    /// How long the poll timer should wait before the next refresh: the poll interval, or the
    /// time left until the rate limit resets if that is longer.
    pub fn next_refresh_in(&self, last: &BoardSnapshot) -> Duration {
        let poll = Duration::from_secs(
            self.settings
                .read()
                .expect("settings lock")
                .poll_interval_secs,
        );
        poll.max(self.backoff_left(last))
    }

    /// How long until the rate limit seen in `last` or in a later refresh resets (zero when
    /// none is in force), capped at the longest backoff.
    pub fn backoff_left(&self, last: &BoardSnapshot) -> Duration {
        let backoff = *self.backoff_until.lock().expect("backoff lock");
        let now = self.clock.now().timestamp();
        [last.rate_limited_until, backoff]
            .into_iter()
            .flatten()
            .max()
            .and_then(|until| Duration::try_from(until.duration_since(now)).ok())
            .unwrap_or_default()
            .min(MAX_BACKOFF)
    }
}

/// Turns a section's error into its message and remembers it for backoff.
fn section<T>(r: Result<T, GhError>, errors: &mut Vec<GhError>) -> Result<T, String> {
    r.map_err(|e| {
        let msg = e.to_string();
        errors.push(e);
        msg
    })
}

/// The latest reset among the rate-limit errors, or `now + 60 s` for one without a reset time.
fn rate_limited_until(errors: &[GhError], now: Timestamp) -> Option<Timestamp> {
    errors
        .iter()
        .filter_map(|e| match e {
            GhError::RateLimited { reset_at } => {
                Some(reset_at.unwrap_or_else(|| now.checked_add(DEFAULT_BACKOFF).unwrap_or(now)))
            }
            _ => None,
        })
        .max()
}

#[cfg(test)]
mod tests {
    use daymark_core::github::{ItemKind, RepoRef, WaitReason, WorkItem};
    use daymark_core::{Clock, WatchedRepo};
    use daymark_github::GhError;
    use jiff::{SignedDuration, ToSpan};

    use crate::engine::testutil::*;

    fn item(n: u64) -> WorkItem {
        WorkItem {
            kind: ItemKind::PullRequest,
            reason: WaitReason::ReviewRequested,
            repo: RepoRef::parse("o/r").unwrap(),
            number: n,
            title: format!("item {n}"),
            url: "https://example.test".into(),
            author: "a".into(),
            updated_at: "2026-03-01T00:00:00Z".parse().unwrap(),
        }
    }

    #[tokio::test]
    async fn refresh_board_partial_failure_keeps_ok_sections() {
        let h = harness(DAY1);
        h.gh.set_waiting_on_me(Ok(vec![item(1)]));
        h.gh.set_my_open_prs(Err(GhError::SsoRequired { org: None }));
        let snap = h.engine.refresh_board().await.unwrap();
        assert_eq!(snap.waiting.as_ref().unwrap().len(), 1);
        assert!(snap.my_prs.is_err());
        assert_eq!(h.engine.cached_board().unwrap().unwrap(), snap);
    }

    #[tokio::test]
    async fn failed_refresh_keeps_previous_cache() {
        let h = harness(DAY1);
        h.gh.set_waiting_on_me(Ok(vec![item(1)]));
        let good = h.engine.refresh_board().await.unwrap();
        h.clock.advance(5.minutes());
        h.gh.set_waiting_on_me(Err(GhError::Network("x".into())));
        h.gh.set_my_open_prs(Err(GhError::Network("x".into())));
        let again = h.engine.refresh_board().await.unwrap();
        assert_eq!(again, good);
        assert_eq!(h.engine.cached_board().unwrap().unwrap(), good);
    }

    #[tokio::test]
    async fn all_failed_without_cache_returns_the_failed_snapshot() {
        let h = harness(DAY1);
        h.gh.set_waiting_on_me(Err(GhError::Network("x".into())));
        h.gh.set_my_open_prs(Err(GhError::Network("x".into())));
        let snap = h.engine.refresh_board().await.unwrap();
        assert!(snap.waiting.is_err() && snap.my_prs.is_err());
        assert!(h.engine.cached_board().unwrap().is_none());
    }

    #[tokio::test]
    async fn no_github_client_yields_failed_snapshot() {
        let h = harness_no_github(DAY1);
        let snap = h.engine.refresh_board().await.unwrap();
        assert!(snap.waiting.is_err() && snap.my_prs.is_err());
    }

    #[tokio::test]
    async fn refresh_queries_each_watched_workflow() {
        let h = harness(DAY1);
        h.settings.write().unwrap().watched = vec![WatchedRepo {
            repo: "o/r".into(),
            workflows: vec!["a.yml".into(), "b.yml".into()],
            branch: Some("main".into()),
        }];
        let snap = h.engine.refresh_board().await.unwrap();
        assert_eq!(snap.deploys.len(), 2);
        assert_eq!(h.gh.workflow_runs_calls(), 2);
        let args = h.gh.workflow_runs_args();
        assert!(args
            .iter()
            .all(|a| a.3 == 5 && a.2.as_deref() == Some("main")));
    }

    #[tokio::test]
    async fn rate_limit_delays_next_refresh() {
        let h = harness(DAY1);
        let reset = h.clock.now().timestamp() + SignedDuration::from_mins(10);
        h.gh.set_waiting_on_me(Err(GhError::RateLimited {
            reset_at: Some(reset),
        }));
        let snap = h.engine.refresh_board().await.unwrap();
        assert_eq!(snap.rate_limited_until, Some(reset));
        let wait = h.engine.next_refresh_in(&snap);
        assert!(
            wait > std::time::Duration::from_secs(599)
                && wait <= std::time::Duration::from_secs(600)
        );
        assert_eq!(
            h.engine.backoff_left(&snap),
            wait,
            "the backoff is what makes it long"
        );

        h.gh.set_waiting_on_me(Ok(vec![]));
        h.clock.advance(11.minutes());
        let ok = h.engine.refresh_board().await.unwrap();
        assert_eq!(ok.rate_limited_until, None);
        assert_eq!(
            h.engine.next_refresh_in(&ok),
            std::time::Duration::from_secs(180)
        );
        assert_eq!(h.engine.backoff_left(&ok), std::time::Duration::ZERO);
    }

    #[tokio::test]
    async fn rate_limit_without_reset_backs_off_a_minute() {
        let h = harness(DAY1);
        h.gh.set_my_open_prs(Err(GhError::RateLimited { reset_at: None }));
        let snap = h.engine.refresh_board().await.unwrap();
        assert_eq!(
            snap.rate_limited_until,
            Some(h.clock.now().timestamp() + SignedDuration::from_secs(60))
        );
    }

    #[tokio::test]
    async fn backoff_survives_a_discarded_all_failed_refresh() {
        let h = harness(DAY1);
        h.settings.write().unwrap().poll_interval_secs = 60;
        h.gh.set_waiting_on_me(Ok(vec![item(1)]));
        let good = h.engine.refresh_board().await.unwrap();
        let reset = h.clock.now().timestamp() + SignedDuration::from_mins(5);
        let limited = GhError::RateLimited {
            reset_at: Some(reset),
        };
        h.gh.set_waiting_on_me(Err(limited.clone()));
        h.gh.set_my_open_prs(Err(limited));
        let kept = h.engine.refresh_board().await.unwrap();
        let mut expected = good.clone();
        expected.rate_limited_until = Some(reset);
        assert_eq!(kept, expected);
        // The cache itself is untouched.
        assert_eq!(h.engine.cached_board().unwrap().unwrap(), good);
        assert!(h.engine.next_refresh_in(&kept) > std::time::Duration::from_secs(290));
    }

    #[tokio::test]
    async fn next_refresh_is_clamped_to_one_hour() {
        let h = harness(DAY1);
        let reset = h.clock.now().timestamp() + SignedDuration::from_hours(48);
        h.gh.set_waiting_on_me(Err(GhError::RateLimited {
            reset_at: Some(reset),
        }));
        let snap = h.engine.refresh_board().await.unwrap();
        assert_eq!(
            h.engine.next_refresh_in(&snap),
            std::time::Duration::from_secs(3600)
        );
    }

    #[tokio::test]
    async fn other_failure_inside_window_keeps_backoff() {
        let h = harness(DAY1);
        let reset = h.clock.now().timestamp() + SignedDuration::from_mins(10);
        let limited = GhError::RateLimited {
            reset_at: Some(reset),
        };
        h.gh.set_waiting_on_me(Err(limited.clone()));
        h.gh.set_my_open_prs(Err(limited));
        h.engine.refresh_board().await.unwrap();
        // Past the reset (no refresh is made inside the window), a refresh fails entirely,
        // but not because of a rate limit.
        h.clock.advance(11.minutes());
        h.gh.set_waiting_on_me(Err(GhError::Network("x".into())));
        h.gh.set_my_open_prs(Err(GhError::Network("x".into())));
        let snap = h.engine.refresh_board().await.unwrap();
        assert_eq!(
            snap.rate_limited_until,
            Some(reset),
            "the old reset stays on it"
        );
        assert_eq!(
            h.engine.next_refresh_in(&snap),
            std::time::Duration::from_secs(180)
        );
    }

    #[tokio::test]
    async fn no_github_calls_inside_the_backoff() {
        let h = harness(DAY1);
        h.settings.write().unwrap().watched = vec![WatchedRepo {
            repo: "o/r".into(),
            workflows: vec!["deploy.yml".into()],
            branch: None,
        }];
        h.gh.set_waiting_on_me(Ok(vec![item(1)]));
        let good = h.engine.refresh_board().await.unwrap();
        let reset = h.clock.now().timestamp() + SignedDuration::from_mins(10);
        h.gh.set_my_open_prs(Err(GhError::RateLimited {
            reset_at: Some(reset),
        }));
        let limited = h.engine.refresh_board().await.unwrap();
        assert_eq!(limited.rate_limited_until, Some(reset));
        let calls = || {
            (
                h.gh.waiting_on_me_calls(),
                h.gh.my_open_prs_calls(),
                h.gh.workflow_runs_calls(),
            )
        };
        let before = calls();

        // Three minutes on (a poll interval), still inside the window: no call at all, and the
        // cache comes back marked with the reset time.
        h.gh.set_my_open_prs(Ok(vec![]));
        h.clock.advance(3.minutes());
        let held = h.engine.refresh_board().await.unwrap();
        assert_eq!(calls(), before);
        assert_eq!(held.rate_limited_until, Some(reset));
        assert_eq!(held.waiting, good.waiting);
        assert!(h.engine.next_refresh_in(&held) > std::time::Duration::from_secs(400));

        // Past the reset, calls resume.
        h.clock.advance(8.minutes());
        let fresh = h.engine.refresh_board().await.unwrap();
        assert_eq!(calls(), (before.0 + 1, before.1 + 1, before.2 + 1));
        assert_eq!(fresh.rate_limited_until, None);
    }

    #[tokio::test]
    async fn backoff_without_cache_returns_the_limit_message() {
        let h = harness(DAY1);
        let reset = h.clock.now().timestamp() + SignedDuration::from_mins(10);
        let limited = GhError::RateLimited {
            reset_at: Some(reset),
        };
        h.gh.set_waiting_on_me(Err(limited.clone()));
        h.gh.set_my_open_prs(Err(limited));
        h.engine.refresh_board().await.unwrap();
        let calls = h.gh.waiting_on_me_calls();
        let held = h.engine.refresh_board().await.unwrap();
        assert_eq!(h.gh.waiting_on_me_calls(), calls);
        assert!(held.waiting.unwrap_err().contains("rate limit"));
        assert_eq!(held.rate_limited_until, Some(reset));
    }
}
