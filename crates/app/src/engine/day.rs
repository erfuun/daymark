//! Start of day (rollover and briefing) and wrap-up.

use std::time::Duration;

use daymark_core::{
    app_day, build_briefing, day_start_instant, Briefing, BriefingInput, DayStart, MergedPr,
};
use daymark_store::{RolloverOutcome, StoreError};
use jiff::{civil::Date, Timestamp};

use super::Engine;

/// How long the morning briefing waits for GitHub's merged-PR list.
const MERGED_TIMEOUT: Duration = Duration::from_secs(15);

impl Engine {
    /// Runs rollover and, on a new app day, builds and stores the morning briefing.
    ///
    /// The first run ever only records the marker (`last_briefing_at`) and returns `None`.
    /// After that a briefing is built whenever the marker lies on an earlier app day than today
    /// and none is stored for today. That does not depend on how many tasks rollover moved, and
    /// it recovers from a crash between rollover and storing the briefing. Overlapping calls run
    /// one after another.
    pub async fn tick(&self) -> Result<Option<Briefing>, StoreError> {
        let _single_flight = self.tick_lock.lock().await;
        let now = self.clock.now();
        let now_ts = now.timestamp();
        let start = self.day_start();
        let today = app_day(&now, start);

        self.store.apply_rollover(today)?;

        let Some(marker) = self.store.last_briefing_at()? else {
            self.store.set_last_briefing_at(now_ts)?;
            return Ok(None);
        };
        // Compare in the current time zone. A clock that went backwards never briefs.
        if app_day(&marker.to_zoned_datetime(now.time_zone().clone()), start) >= today {
            return Ok(None);
        }
        if let Some(existing) = self.store.briefing(today)? {
            // Stored by a tick that crashed before moving the marker. Resume from the end of
            // that briefing's window so PRs merged since then still show up in the next one.
            self.store.set_last_briefing_at(existing.until)?;
            return Ok(None);
        }

        let briefing = self.compose(today, marker, now_ts).await?;
        self.store.put_briefing(&briefing)?;
        self.store.set_last_briefing_at(now_ts)?;
        Ok(Some(briefing))
    }

    /// Runs only the rollover part of [`Engine::tick`]: carries open tasks from earlier days
    /// onto the clock's app day, once per app day. Needs no GitHub, so startup runs it before
    /// token discovery and Today shows yesterday's open tasks at once. The briefing is left to
    /// the next tick, whose trigger does not depend on what rollover moved. Runs one at a time
    /// with `tick`.
    pub async fn roll_over(&self) -> Result<RolloverOutcome, StoreError> {
        let _single_flight = self.tick_lock.lock().await;
        let today = app_day(&self.clock.now(), self.day_start());
        self.store.apply_rollover(today)
    }

    /// Builds the briefing for the current app day so far (since the day started). Not stored.
    ///
    /// The day is [`Engine::today`], the day Today shows. Its window starts at that day's start
    /// hour. When the day start was moved later than the current hour, the day began before
    /// that hour: the window then starts when its morning briefing was built (the tick that
    /// rolled over to it), or at midnight if there is none.
    pub async fn wrap_up(&self) -> Result<Briefing, StoreError> {
        let now = self.clock.now();
        let until = now.timestamp();
        let today = self.today();
        let tz = now.time_zone();
        let mut since = day_start_instant(today, self.day_start(), tz);
        if since > until {
            since = match self.store.briefing(today)? {
                Some(morning) if morning.until <= until => morning.until,
                _ => day_start_instant(today, DayStart::new(0).expect("hour 0 is valid"), tz),
            };
        }
        self.compose(today, since, until).await
    }

    /// Cached board snapshot, if any.
    pub fn cached_board(&self) -> Result<Option<daymark_core::BoardSnapshot>, StoreError> {
        self.store.board()
    }

    /// Days that have a stored briefing, newest first.
    pub fn briefing_days(&self) -> Result<Vec<Date>, StoreError> {
        self.store.briefing_days()
    }

    /// The stored briefing for `day`.
    pub fn briefing(&self, day: Date) -> Result<Option<Briefing>, StoreError> {
        self.store.briefing(day)
    }

    /// Today's stored briefing, if the user has not seen it yet. Older days never count: a
    /// briefing the user missed yesterday is in the history, not a first screen.
    pub fn unseen_briefing_today(&self) -> Result<Option<Briefing>, StoreError> {
        let today = self.today();
        if self.store.briefing_seen()? == Some(today) {
            return Ok(None);
        }
        self.store.briefing(today)
    }

    /// Records that the user has seen the briefing for `day`, so a restart does not show it
    /// as the first screen again.
    pub fn mark_briefing_seen(&self, day: Date) -> Result<(), StoreError> {
        self.store.set_briefing_seen(day)
    }

    async fn compose(
        &self,
        today: Date,
        since: Timestamp,
        until: Timestamp,
    ) -> Result<Briefing, StoreError> {
        let merged = self.merged_since(since).await;
        let completed = self.store.completed_between(since, until)?;
        let tasks = self.store.tasks_on(today)?;
        let board = self.store.board()?;
        Ok(build_briefing(BriefingInput {
            day: today,
            since,
            until,
            completed: &completed,
            today: &tasks,
            merged,
            board: board.as_ref(),
        }))
    }

    /// `None` when there is no client, GitHub errors, or it takes longer than 15 s.
    async fn merged_since(&self, since: Timestamp) -> Option<Vec<MergedPr>> {
        let gh = self.github()?;
        match tokio::time::timeout(MERGED_TIMEOUT, gh.merged_by_me_since(since)).await {
            Ok(Ok(list)) => Some(list),
            Ok(Err(e)) => {
                tracing::warn!("merged PR lookup failed: {e}");
                None
            }
            Err(_) => {
                tracing::warn!("merged PR lookup timed out");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use daymark_github::GhError;
    use daymark_store::RolloverOutcome;
    use jiff::ToSpan;

    use crate::engine::testutil::*;

    #[tokio::test]
    async fn unseen_briefing_is_today_only_until_seen() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        assert_eq!(
            h.engine.unseen_briefing_today().unwrap(),
            None,
            "none built"
        );
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(h.engine.unseen_briefing_today().unwrap(), Some(b.clone()));
        h.engine.mark_briefing_seen(b.day).unwrap();
        assert_eq!(h.engine.unseen_briefing_today().unwrap(), None);

        // Yesterday's unseen briefing is not offered: today has none.
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        h.clock.advance(1.day());
        h.engine.tick().await.unwrap().expect("briefing");
        h.clock.advance(1.day());
        h.engine.store.apply_rollover(h.engine.today()).unwrap();
        assert_eq!(h.engine.unseen_briefing_today().unwrap(), None);
    }

    #[tokio::test]
    async fn first_run_sets_marker_no_briefing() {
        let h = harness(DAY1);
        assert!(h.engine.tick().await.unwrap().is_none());
        assert!(h.engine.briefing_days().unwrap().is_empty());
        assert!(h.engine.store.last_briefing_at().unwrap().is_some());
    }

    #[tokio::test]
    async fn new_day_builds_one_briefing() {
        let h = harness(DAY1);
        assert!(h.engine.tick().await.unwrap().is_none());
        let day = h.engine.today();
        let a = h.engine.add_task("A", day).unwrap();
        h.engine.add_task("B", day).unwrap();
        h.engine.complete_task(a.id).unwrap();
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        let completed: Vec<_> = b.completed.iter().map(|l| l.title.as_str()).collect();
        assert_eq!(completed, ["A"]);
        assert_eq!(b.carried_over.len(), 1);
        assert_eq!(b.carried_over[0].title, "B");
        assert_eq!(b.carried_over[0].carried_over, 1);
        assert_eq!(b.day, h.engine.today());
        assert_eq!(h.engine.briefing(b.day).unwrap().unwrap(), b);
        assert!(h.engine.tick().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn roll_over_needs_no_github_and_the_later_tick_still_briefs() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        let day1 = h.engine.today();
        h.engine.add_task("B", day1).unwrap();
        h.clock.advance(1.day());
        // Startup before GitHub discovery has answered.
        h.engine.set_github(None);
        assert_eq!(
            h.engine.roll_over().await.unwrap(),
            RolloverOutcome::Rolled { moved: 1 }
        );
        let day2 = h.engine.today();
        let today = h.engine.tasks_on(day2).unwrap();
        assert_eq!((today.len(), today[0].carried_over), (1, 1));
        assert!(h.engine.tasks_on(day1).unwrap().is_empty());
        assert!(
            h.engine.briefing(day2).unwrap().is_none(),
            "no briefing yet"
        );
        assert_eq!(
            h.engine.roll_over().await.unwrap(),
            RolloverOutcome::AlreadyDone
        );

        // Discovery answers; the first tick briefs with merged PRs and counts B once.
        h.engine.set_github(Some(h.gh.clone()));
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(b.carried_over.len(), 1);
        assert_eq!(b.carried_over[0].carried_over, 1);
        assert_eq!(b.merged, Some(Vec::new()));
        assert_eq!(h.gh.merged_by_me_since_calls(), 1);
    }

    #[tokio::test]
    async fn tick_after_sleep_across_midnight_rolls_once() {
        let h = harness("2026-03-02T23:00:00+03:30[Asia/Tehran]");
        assert!(h.engine.tick().await.unwrap().is_none());
        h.engine.add_task("B", h.engine.today()).unwrap();
        h.clock
            .set("2026-03-04T10:00:00+03:30[Asia/Tehran]".parse().unwrap());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(b.carried_over.len(), 1);
        assert_eq!(b.carried_over[0].carried_over, 1);
        assert!(h.engine.tick().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn new_day_with_no_open_tasks_still_briefs() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert!(b.today.is_empty() && b.completed.is_empty());
    }

    #[tokio::test]
    async fn briefing_built_after_crash_between_rollover_and_store() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        h.engine.add_task("B", h.engine.today()).unwrap();
        h.clock.advance(1.day());
        // Simulate a crash after rollover but before the briefing was stored.
        let day2 = h.engine.today();
        h.engine.store.apply_rollover(day2).unwrap();
        assert!(h.engine.briefing(day2).unwrap().is_none());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(b.carried_over.len(), 1);
        assert!(h.engine.briefing(day2).unwrap().is_some());
        assert!(h.engine.tick().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn recovery_resumes_marker_from_stored_briefing_window() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        // Crash after put_briefing, before the marker moved: marker is old again.
        let old = b.since;
        h.engine.store.set_last_briefing_at(old).unwrap();
        h.clock.advance(2.hours());
        assert!(h.engine.tick().await.unwrap().is_none());
        assert_eq!(h.engine.store.last_briefing_at().unwrap(), Some(b.until));
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_ticks_build_one_briefing() {
        let h = harness_slow(DAY1, Duration::from_secs(1));
        h.engine.tick().await.unwrap();
        h.clock.advance(1.day());
        let (a, b) = tokio::join!(h.engine.tick(), h.engine.tick());
        let some = [a.unwrap(), b.unwrap()]
            .into_iter()
            .filter(Option::is_some)
            .count();
        assert_eq!(some, 1);
        assert_eq!(h.engine.briefing_days().unwrap().len(), 1);
        assert_eq!(h.gh.merged_by_me_since_calls(), 1);
    }

    #[tokio::test]
    async fn before_day_start_is_still_yesterday() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        h.clock
            .set("2026-03-03T03:30:00+03:30[Asia/Tehran]".parse().unwrap());
        assert!(h.engine.tick().await.unwrap().is_none());
        assert!(h.engine.briefing_days().unwrap().is_empty());
    }

    #[tokio::test]
    async fn briefing_built_when_github_down() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        h.gh.set_merged_by_me_since(Err(GhError::Network("down".into())));
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(b.merged, None);
        assert!(h.engine.briefing(b.day).unwrap().is_some());
    }

    #[tokio::test]
    async fn briefing_without_github_client() {
        let h = harness_no_github(DAY1);
        h.engine.tick().await.unwrap();
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(b.merged, None);
    }

    #[tokio::test]
    async fn briefing_merged_is_some_when_github_answers() {
        let h = harness(DAY1);
        h.engine.tick().await.unwrap();
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(b.merged, Some(vec![]));
        assert_eq!(h.gh.merged_since_args().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_merged_lookup_times_out() {
        let h = harness_slow(DAY1, Duration::from_secs(60));
        h.engine.tick().await.unwrap();
        h.clock.advance(1.day());
        let b = h.engine.tick().await.unwrap().expect("briefing");
        assert_eq!(b.merged, None);
    }

    #[tokio::test]
    async fn wrap_up_covers_today_only() {
        let h = harness(DAY1);
        let day = h.engine.today();
        let old = h.engine.add_task("yesterday", day).unwrap();
        h.engine.complete_task(old.id).unwrap();
        h.clock.advance(1.day());
        let new = h.engine.add_task("today", h.engine.today()).unwrap();
        h.clock.advance(1.hour());
        h.engine.complete_task(new.id).unwrap();
        h.clock.advance(1.hour());
        let b = h.engine.wrap_up().await.unwrap();
        let completed: Vec<_> = b.completed.iter().map(|l| l.title.as_str()).collect();
        assert_eq!(completed, ["today"]);
        assert_eq!(b.day, h.engine.today());
        assert!(h.engine.briefing_days().unwrap().is_empty());
    }

    #[tokio::test]
    async fn wrap_up_after_a_later_day_start_covers_the_day_today_shows() {
        let h = harness("2026-03-02T05:00:00+03:30[Asia/Tehran]");
        let d = h.engine.today();
        h.engine.tick().await.unwrap();
        h.settings.write().unwrap().day_start_hour = 6;
        let t = h.engine.add_task("early", h.engine.today()).unwrap();
        h.clock.advance(10.minutes());
        h.engine.complete_task(t.id).unwrap();
        h.clock.advance(20.minutes());

        // 05:30: before the new 06:00 start, but Today shows D.
        let b = h.engine.wrap_up().await.unwrap();
        assert_eq!(b.day, d);
        assert_eq!(b.day, h.engine.today());
        assert!(b.since <= b.until, "{} > {}", b.since, b.until);
        let completed: Vec<_> = b.completed.iter().map(|l| l.title.as_str()).collect();
        assert_eq!(completed, ["early"]);
    }
}
