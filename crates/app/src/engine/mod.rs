//! The headless application engine: start of day, board refresh, wrap-up and task operations.
//!
//! No UI code lives here, so everything is testable with a temp store, a fake clock and a fake
//! GitHub source.

mod board;
mod day;

use std::sync::{Arc, Mutex, RwLock};

use daymark_core::{app_day, Clock, DayStart, Settings, Task, TaskError, TaskId};
use daymark_github::GitHubSource;
use daymark_store::{Store, StoreError};
use jiff::{civil::Date, Span, Timestamp};

/// Errors from task operations.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The task was invalid.
    #[error(transparent)]
    Task(#[from] TaskError),
    /// A task cannot be moved to a day before today: no view shows past days.
    #[error("Not moved: {0} is in the past")]
    PastDay(Date),
}

/// Orchestrates the store, the GitHub source and the clock for the UI.
pub struct Engine {
    store: Store,
    gh: RwLock<Option<Arc<dyn GitHubSource>>>,
    clock: Arc<dyn Clock>,
    settings: Arc<RwLock<Settings>>,
    /// Held for the whole of `tick`, so overlapping timer ticks run one after another.
    tick_lock: tokio::sync::Mutex<()>,
    /// Backoff from the latest refresh, kept even when its snapshot was discarded.
    backoff_until: Mutex<Option<Timestamp>>,
}

impl Engine {
    /// Creates an engine. `gh` is `None` when token discovery failed.
    pub fn new(
        store: Store,
        gh: Option<Arc<dyn GitHubSource>>,
        clock: Arc<dyn Clock>,
        settings: Arc<RwLock<Settings>>,
    ) -> Engine {
        Engine {
            store,
            gh: RwLock::new(gh),
            clock,
            settings,
            tick_lock: tokio::sync::Mutex::new(()),
            backoff_until: Mutex::new(None),
        }
    }

    /// Replaces the GitHub source (for example after the user signs in with `gh`).
    pub fn set_github(&self, gh: Option<Arc<dyn GitHubSource>>) {
        *self.gh.write().expect("gh lock") = gh;
    }

    pub(crate) fn github(&self) -> Option<Arc<dyn GitHubSource>> {
        self.gh.read().expect("gh lock").clone()
    }

    pub(crate) fn day_start(&self) -> DayStart {
        self.settings.read().expect("settings lock").day_start()
    }

    /// The current app day: the clock's app day, but never before the last rollover.
    ///
    /// Moving the day start later than the current hour makes the clock's app day step back
    /// to a day rollover has already passed. Tasks added to that day would never roll over
    /// (rollover is done for the newer day) and drop out of every view, so today stays on the
    /// rollover day until the clock catches up. The store's own rule, that a clock running
    /// backwards never rolls over again, is unchanged.
    pub fn today(&self) -> Date {
        let day = app_day(&self.clock.now(), self.day_start());
        match self.store.last_rollover_day() {
            Ok(Some(last)) => day.max(last),
            Ok(None) => day,
            Err(e) => {
                tracing::warn!("could not read the last rollover day: {e}");
                day
            }
        }
    }

    /// Adds an open task at the end of `day`.
    pub fn add_task(&self, title: &str, day: Date) -> Result<Task, EngineError> {
        let position = self.store.next_position(day)?;
        let task = Task::new(title, day, position, self.clock.now().timestamp())?;
        self.store.insert_task(&task)?;
        Ok(task)
    }

    /// Reads, changes and writes a task in one store transaction, so `f` sees the row as
    /// committed now: a rollover that ran since the caller's last read is kept, never undone by
    /// a stale copy.
    fn change(
        &self,
        id: TaskId,
        f: impl FnOnce(&mut Task) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        self.store.update_task_with(id, f)?;
        Ok(())
    }

    /// Marks a task done now.
    pub fn complete_task(&self, id: TaskId) -> Result<(), EngineError> {
        let now = self.clock.now().timestamp();
        self.change(id, |t| {
            t.complete(now);
            Ok(())
        })
    }

    /// Reopens a done or dropped task.
    pub fn reopen_task(&self, id: TaskId) -> Result<(), EngineError> {
        self.change(id, |t| {
            t.reopen();
            Ok(())
        })
    }

    /// Marks a task dropped.
    pub fn drop_task(&self, id: TaskId) -> Result<(), EngineError> {
        self.change(id, |t| {
            t.drop_task();
            Ok(())
        })
    }

    /// Moves a task to `position` on `day`. A day before [`Engine::today`] is refused, as the
    /// Tasks view refuses it: no view shows past days, and a drag from a list loaded before
    /// rollover may still name yesterday.
    pub fn move_task(&self, id: TaskId, day: Date, position: u32) -> Result<(), EngineError> {
        if day < self.today() {
            return Err(EngineError::PastDay(day));
        }
        self.store.move_task(id, day, position)?;
        Ok(())
    }

    /// Edits title, notes and link. The title is normalized and validated as in `Task::new`.
    ///
    /// The views edit one part at a time ([`Engine::rename_task`], [`Engine::set_details`]);
    /// this one-call form is kept for the engine API and its tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn edit_task(
        &self,
        id: TaskId,
        title: &str,
        notes: Option<String>,
        link: Option<String>,
    ) -> Result<(), EngineError> {
        self.change(id, |t| {
            t.title = normalized_title(title, t)?;
            t.notes = notes;
            t.link = link;
            Ok(())
        })
    }

    /// Renames a task, keeping its notes and link as stored now. The title is normalized and
    /// validated as in `Task::new`.
    pub fn rename_task(&self, id: TaskId, title: &str) -> Result<(), EngineError> {
        self.change(id, |t| {
            t.title = normalized_title(title, t)?;
            Ok(())
        })
    }

    /// Sets a task's notes and link, keeping its title as stored now.
    pub fn set_details(
        &self,
        id: TaskId,
        notes: Option<String>,
        link: Option<String>,
    ) -> Result<(), EngineError> {
        self.change(id, |t| {
            t.notes = notes;
            t.link = link;
            Ok(())
        })
    }

    /// All tasks on `day`, in position order.
    pub fn tasks_on(&self, day: Date) -> Result<Vec<Task>, StoreError> {
        self.store.tasks_on(day)
    }

    /// The tasks on each of the next `days` days after today.
    pub fn upcoming(&self, days: u8) -> Result<Vec<(Date, Vec<Task>)>, StoreError> {
        let today = self.today();
        (1..=i64::from(days))
            .map(|i| {
                let day = today
                    .checked_add(Span::new().days(i))
                    .expect("date within range");
                Ok((day, self.store.tasks_on(day)?))
            })
            .collect()
    }

    /// Every task dated more than `days` days after today, in (day, position) order.
    pub fn later(&self, days: u8) -> Result<Vec<Task>, StoreError> {
        let from = self
            .today()
            .checked_add(Span::new().days(i64::from(days) + 1))
            .expect("date within range");
        self.store.tasks_between(from, Date::MAX)
    }
}

/// `title` normalized and validated as `Task::new` does it, for an existing task `t`.
fn normalized_title(title: &str, t: &Task) -> Result<String, TaskError> {
    Ok(Task::new(title, t.day, t.position, t.created_at)?.title)
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::sync::{Arc, RwLock};
    use std::time::Duration;

    use async_trait::async_trait;
    use daymark_core::github::{MergedPr, PullRequest, RepoRef, WorkItem, WorkflowRun};
    use daymark_core::{FakeClock, Settings};
    use daymark_github::{FakeGitHub, GhError, GitHubSource};
    use daymark_store::Store;
    use jiff::Timestamp;

    use super::Engine;

    /// A fake whose `merged_by_me_since` waits `delay` (tokio time) before answering.
    pub struct SlowMerged {
        pub inner: Arc<FakeGitHub>,
        pub delay: Duration,
    }

    #[async_trait]
    impl GitHubSource for SlowMerged {
        async fn waiting_on_me(&self) -> Result<Vec<WorkItem>, GhError> {
            self.inner.waiting_on_me().await
        }
        async fn my_open_prs(&self) -> Result<Vec<PullRequest>, GhError> {
            self.inner.my_open_prs().await
        }
        async fn merged_by_me_since(&self, since: Timestamp) -> Result<Vec<MergedPr>, GhError> {
            tokio::time::sleep(self.delay).await;
            self.inner.merged_by_me_since(since).await
        }
        async fn workflow_runs(
            &self,
            repo: &RepoRef,
            workflow_file: &str,
            branch: Option<&str>,
            limit: u8,
        ) -> Result<Vec<WorkflowRun>, GhError> {
            self.inner
                .workflow_runs(repo, workflow_file, branch, limit)
                .await
        }
    }

    pub struct Harness {
        pub engine: Engine,
        pub clock: Arc<FakeClock>,
        pub gh: Arc<FakeGitHub>,
        pub settings: Arc<RwLock<Settings>>,
        pub _dir: tempfile::TempDir,
    }

    /// Day 1 at 09:00 in Asia/Tehran (day start 04:00).
    pub const DAY1: &str = "2026-03-02T09:00:00+03:30[Asia/Tehran]";

    pub fn harness(start: &str) -> Harness {
        build(start, |gh| Some(gh as Arc<dyn GitHubSource>))
    }

    pub fn harness_slow(start: &str, delay: Duration) -> Harness {
        build(start, |inner| {
            Some(Arc::new(SlowMerged { inner, delay }) as Arc<dyn GitHubSource>)
        })
    }

    pub fn harness_no_github(start: &str) -> Harness {
        harness_no_github_in(tempfile::tempdir().unwrap(), start)
    }

    /// Like [`harness_no_github`], over the store file `t.redb` in `dir`, which the test may
    /// have filled beforehand (see [`DB_FILE`]).
    pub fn harness_no_github_in(dir: tempfile::TempDir, start: &str) -> Harness {
        build_in(dir, start, |_| None)
    }

    /// The store file's name inside the harness's temp dir.
    pub const DB_FILE: &str = "t.redb";

    fn build(
        start: &str,
        make: impl FnOnce(Arc<FakeGitHub>) -> Option<Arc<dyn GitHubSource>>,
    ) -> Harness {
        build_in(tempfile::tempdir().unwrap(), start, make)
    }

    fn build_in(
        dir: tempfile::TempDir,
        start: &str,
        make: impl FnOnce(Arc<FakeGitHub>) -> Option<Arc<dyn GitHubSource>>,
    ) -> Harness {
        let store = Store::open(&dir.path().join(DB_FILE)).unwrap();
        let clock = Arc::new(FakeClock::new(start.parse().unwrap()));
        let gh = Arc::new(FakeGitHub::new());
        let settings = Arc::new(RwLock::new(Settings::default()));
        let engine = Engine::new(store, make(gh.clone()), clock.clone(), settings.clone());
        Harness {
            engine,
            clock,
            gh,
            settings,
            _dir: dir,
        }
    }
}

#[cfg(test)]
mod tests {
    use daymark_core::TaskError;
    use jiff::ToSpan;

    use super::testutil::*;
    use super::EngineError;

    #[tokio::test]
    async fn add_task_appends_position() {
        let h = harness(DAY1);
        let day = h.engine.today();
        let a = h.engine.add_task("a", day).unwrap();
        let b = h.engine.add_task("b", day).unwrap();
        assert_eq!((a.position, b.position), (0, 1));
        assert_eq!(h.engine.tasks_on(day).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn edit_task_rejects_empty_title() {
        let h = harness(DAY1);
        let t = h.engine.add_task("keep me", h.engine.today()).unwrap();
        let err = h.engine.edit_task(t.id, "  ", None, None).unwrap_err();
        assert!(matches!(err, EngineError::Task(TaskError::EmptyTitle)));
        let stored = h.engine.tasks_on(t.day).unwrap();
        assert_eq!(stored[0].title, "keep me");
    }

    #[tokio::test]
    async fn edit_task_normalizes_title_and_sets_fields() {
        let h = harness(DAY1);
        let t = h.engine.add_task("x", h.engine.today()).unwrap();
        h.engine
            .edit_task(t.id, "  new   title ", Some("n".into()), Some("l".into()))
            .unwrap();
        let s = &h.engine.tasks_on(t.day).unwrap()[0];
        assert_eq!(s.title, "new title");
        assert_eq!(s.notes.as_deref(), Some("n"));
        assert_eq!(s.link.as_deref(), Some("l"));
    }

    #[tokio::test]
    async fn complete_reopen_drop_and_missing() {
        let h = harness(DAY1);
        let t = h.engine.add_task("x", h.engine.today()).unwrap();
        h.engine.complete_task(t.id).unwrap();
        let s = &h.engine.tasks_on(t.day).unwrap()[0];
        assert!(s.completed_at.is_some());
        h.engine.reopen_task(t.id).unwrap();
        assert!(h.engine.tasks_on(t.day).unwrap()[0].completed_at.is_none());
        h.engine.drop_task(t.id).unwrap();
        assert_eq!(
            h.engine.tasks_on(t.day).unwrap()[0].status,
            daymark_core::TaskStatus::Dropped
        );
        let missing = daymark_core::TaskId::new();
        assert!(h.engine.complete_task(missing).is_err());
    }

    #[tokio::test]
    async fn today_never_goes_behind_the_last_rollover() {
        let h = harness("2026-03-02T05:00:00+03:30[Asia/Tehran]");
        let d = h.engine.today();
        h.engine.tick().await.unwrap();
        h.settings.write().unwrap().day_start_hour = 6;
        assert_eq!(
            h.engine.today(),
            d,
            "05:00 is before 06:00 but D already rolled over"
        );
        // 07:00 the next day is past the new 06:00 start: the clock leads again.
        h.clock.advance(1.day());
        h.clock.advance(2.hours());
        assert_eq!(h.engine.today(), d.checked_add(1.day()).unwrap());
    }

    #[tokio::test]
    async fn rename_and_details_change_only_their_fields() {
        let h = harness(DAY1);
        let t = h.engine.add_task("old", h.engine.today()).unwrap();
        h.engine
            .set_details(t.id, Some("n".into()), Some("https://x.test".into()))
            .unwrap();
        h.engine.rename_task(t.id, "new").unwrap();
        let s = &h.engine.tasks_on(t.day).unwrap()[0];
        assert_eq!(s.title, "new");
        assert_eq!(s.notes.as_deref(), Some("n"));
        assert_eq!(s.link.as_deref(), Some("https://x.test"));
        h.engine.set_details(t.id, None, None).unwrap();
        let s = &h.engine.tasks_on(t.day).unwrap()[0];
        assert_eq!((s.title.as_str(), s.notes.as_deref()), ("new", None));
        assert!(matches!(
            h.engine.rename_task(t.id, " "),
            Err(EngineError::Task(TaskError::EmptyTitle))
        ));
    }

    #[tokio::test]
    async fn later_lists_tasks_beyond_the_window() {
        let h = harness(DAY1);
        let today = h.engine.today();
        h.engine
            .add_task("in window", today.checked_add(7.days()).unwrap())
            .unwrap();
        h.engine
            .add_task("far", today.checked_add(90.days()).unwrap())
            .unwrap();
        h.engine
            .add_task("near", today.checked_add(8.days()).unwrap())
            .unwrap();
        let later: Vec<_> = h
            .engine
            .later(7)
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect();
        assert_eq!(later, ["near", "far"]);
    }

    #[tokio::test]
    async fn move_task_refuses_a_past_day() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        let today = h.engine.today();
        let yesterday = today.checked_sub(1.day()).unwrap();
        let t = h.engine.add_task("x", today).unwrap();
        // A drop from a snapshot taken before rollover still names the old day.
        let err = h.engine.move_task(t.id, yesterday, 0).unwrap_err();
        assert!(matches!(err, EngineError::PastDay(d) if d == yesterday));
        assert_eq!(
            err.to_string(),
            format!("Not moved: {yesterday} is in the past")
        );
        assert!(h.engine.tasks_on(yesterday).unwrap().is_empty());
        assert_eq!(h.engine.tasks_on(today).unwrap().len(), 1);
        // Today itself is fine.
        h.engine.move_task(t.id, today, 0).unwrap();
    }

    #[tokio::test]
    async fn move_task_and_upcoming() {
        let h = harness(DAY1);
        let today = h.engine.today();
        let tomorrow = today.checked_add(1.day()).unwrap();
        let t = h.engine.add_task("x", today).unwrap();
        h.engine.move_task(t.id, tomorrow, 0).unwrap();
        let up = h.engine.upcoming(3).unwrap();
        assert_eq!(up.len(), 3);
        assert_eq!(up[0].0, tomorrow);
        assert_eq!(up[0].1.len(), 1);
        assert!(up[1].1.is_empty());
    }
}
