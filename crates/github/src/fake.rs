//! In-memory [`GitHubSource`] for tests (feature `fake`).

use std::sync::Mutex;

use async_trait::async_trait;
use daymark_core::github::{MergedPr, PullRequest, RepoRef, WorkItem, WorkflowRun};
use jiff::Timestamp;

use crate::{GhError, GitHubSource};

/// Arguments of one `workflow_runs` call.
type RunsCall = (RepoRef, String, Option<String>, u8);

struct State {
    waiting: Result<Vec<WorkItem>, GhError>,
    my_prs: Result<Vec<PullRequest>, GhError>,
    merged: Result<Vec<MergedPr>, GhError>,
    runs: Result<Vec<WorkflowRun>, GhError>,
    waiting_calls: usize,
    my_prs_calls: usize,
    merged_calls: Vec<Timestamp>,
    runs_calls: Vec<RunsCall>,
}

/// A [`GitHubSource`] whose responses are set by the test and whose calls are counted.
///
/// Every method starts out returning an empty list.
pub struct FakeGitHub {
    state: Mutex<State>,
}

impl Default for FakeGitHub {
    fn default() -> Self {
        FakeGitHub {
            state: Mutex::new(State {
                waiting: Ok(Vec::new()),
                my_prs: Ok(Vec::new()),
                merged: Ok(Vec::new()),
                runs: Ok(Vec::new()),
                waiting_calls: 0,
                my_prs_calls: 0,
                merged_calls: Vec::new(),
                runs_calls: Vec::new(),
            }),
        }
    }
}

impl FakeGitHub {
    /// A fake that returns empty lists.
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("fake lock")
    }

    /// Sets the response of [`GitHubSource::waiting_on_me`].
    pub fn set_waiting_on_me(&self, r: Result<Vec<WorkItem>, GhError>) {
        self.state().waiting = r;
    }

    /// Sets the response of [`GitHubSource::my_open_prs`].
    pub fn set_my_open_prs(&self, r: Result<Vec<PullRequest>, GhError>) {
        self.state().my_prs = r;
    }

    /// Sets the response of [`GitHubSource::merged_by_me_since`].
    pub fn set_merged_by_me_since(&self, r: Result<Vec<MergedPr>, GhError>) {
        self.state().merged = r;
    }

    /// Sets the response of [`GitHubSource::workflow_runs`] (returned for every repo and workflow).
    pub fn set_workflow_runs(&self, r: Result<Vec<WorkflowRun>, GhError>) {
        self.state().runs = r;
    }

    /// Number of `waiting_on_me` calls so far.
    pub fn waiting_on_me_calls(&self) -> usize {
        self.state().waiting_calls
    }

    /// Number of `my_open_prs` calls so far.
    pub fn my_open_prs_calls(&self) -> usize {
        self.state().my_prs_calls
    }

    /// Number of `merged_by_me_since` calls so far.
    pub fn merged_by_me_since_calls(&self) -> usize {
        self.state().merged_calls.len()
    }

    /// The `since` argument of every `merged_by_me_since` call, in order.
    pub fn merged_since_args(&self) -> Vec<Timestamp> {
        self.state().merged_calls.clone()
    }

    /// Number of `workflow_runs` calls so far.
    pub fn workflow_runs_calls(&self) -> usize {
        self.state().runs_calls.len()
    }

    /// The `(repo, workflow_file, branch, limit)` of every `workflow_runs` call, in order.
    pub fn workflow_runs_args(&self) -> Vec<(RepoRef, String, Option<String>, u8)> {
        self.state().runs_calls.clone()
    }
}

#[async_trait]
impl GitHubSource for FakeGitHub {
    async fn waiting_on_me(&self) -> Result<Vec<WorkItem>, GhError> {
        let mut s = self.state();
        s.waiting_calls += 1;
        s.waiting.clone()
    }

    async fn my_open_prs(&self) -> Result<Vec<PullRequest>, GhError> {
        let mut s = self.state();
        s.my_prs_calls += 1;
        s.my_prs.clone()
    }

    async fn merged_by_me_since(&self, since: Timestamp) -> Result<Vec<MergedPr>, GhError> {
        let mut s = self.state();
        s.merged_calls.push(since);
        s.merged.clone()
    }

    async fn workflow_runs(
        &self,
        repo: &RepoRef,
        workflow_file: &str,
        branch: Option<&str>,
        limit: u8,
    ) -> Result<Vec<WorkflowRun>, GhError> {
        let mut s = self.state();
        s.runs_calls.push((
            repo.clone(),
            workflow_file.to_string(),
            branch.map(str::to_string),
            limit,
        ));
        s.runs.clone()
    }
}
