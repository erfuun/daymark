//! Public-API tests for briefings, the briefing marker and the board cache.
//! The garbage-bytes cache test lives in `src/tests.rs` (needs raw tables).

use daymark_core::{
    BoardSnapshot, Briefing, CiState, DeployStatus, MergedPr, PullRequest, RepoRef, ReviewState,
    TaskLine,
};
use daymark_store::Store;
use jiff::civil::{date, Date};
use jiff::Timestamp;

fn store() -> (tempfile::TempDir, Store) {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&d.path().join("x.redb")).unwrap();
    (d, s)
}

fn ts(secs: i64) -> Timestamp {
    Timestamp::from_second(secs).unwrap()
}

fn repo() -> RepoRef {
    RepoRef::parse("acme/widgets").unwrap()
}

fn pr() -> PullRequest {
    PullRequest {
        repo: repo(),
        number: 7,
        title: "Fix it".into(),
        url: "https://github.com/acme/widgets/pull/7".into(),
        draft: false,
        ci: CiState::Failing,
        review: ReviewState::None,
        mergeable: Some(true),
        updated_at: ts(1_800_000_100),
    }
}

fn line(title: &str, n: u32) -> TaskLine {
    TaskLine {
        title: title.into(),
        carried_over: n,
    }
}

fn briefing(day: Date) -> Briefing {
    Briefing {
        day,
        since: ts(1_800_000_000),
        until: ts(1_800_086_400),
        completed: vec![line("done", 0)],
        merged: Some(vec![MergedPr {
            repo: repo(),
            number: 3,
            title: "Merged".into(),
            url: "https://github.com/acme/widgets/pull/3".into(),
            merged_at: ts(1_800_000_050),
        }]),
        carried_over: vec![line("old", 2)],
        today: vec![line("old", 2), line("new", 0)],
        waiting_count: Some(4),
        failing_prs: Some(vec![pr()]),
    }
}

fn board(secs: i64) -> BoardSnapshot {
    BoardSnapshot {
        waiting: Ok(vec![]),
        my_prs: Ok(vec![pr()]),
        deploys: vec![DeployStatus {
            repo: repo(),
            workflow: "deploy.yml".into(),
            runs: Err("boom".into()),
        }],
        fetched_at: ts(secs),
        rate_limited_until: Some(ts(secs + 60)),
    }
}

#[test]
fn briefing_roundtrip() {
    let (_d, s) = store();
    let day = date(2026, 11, 27);
    assert_eq!(s.briefing(day).unwrap(), None);
    let b = briefing(day);
    s.put_briefing(&b).unwrap();
    assert_eq!(s.briefing(day).unwrap(), Some(b));
    assert_eq!(s.briefing(date(2026, 11, 26)).unwrap(), None);

    let mut b2 = briefing(day);
    b2.merged = None;
    b2.waiting_count = None;
    b2.failing_prs = None;
    s.put_briefing(&b2).unwrap();
    assert_eq!(s.briefing(day).unwrap(), Some(b2));
    assert_eq!(s.briefing_days().unwrap(), vec![day]);
}

#[test]
fn briefing_days_newest_first() {
    let (_d, s) = store();
    let days = [
        date(2026, 1, 5),
        date(2026, 11, 27),
        date(2025, 12, 31),
        date(2026, 2, 1),
    ];
    for d in days {
        s.put_briefing(&briefing(d)).unwrap();
    }
    assert_eq!(
        s.briefing_days().unwrap(),
        vec![
            date(2026, 11, 27),
            date(2026, 2, 1),
            date(2026, 1, 5),
            date(2025, 12, 31)
        ]
    );
}

#[test]
fn board_cache_roundtrip() {
    let (_d, s) = store();
    assert_eq!(s.board().unwrap(), None);
    let b = board(1_800_000_000);
    s.put_board(&b).unwrap();
    assert_eq!(s.board().unwrap(), Some(b));
}

#[test]
fn board_overwrite_replaces() {
    let (_d, s) = store();
    s.put_board(&board(1_800_000_000)).unwrap();
    let newer = board(1_800_000_500);
    s.put_board(&newer).unwrap();
    assert_eq!(s.board().unwrap(), Some(newer));
}

#[test]
fn briefing_seen_roundtrip() {
    let (_d, s) = store();
    // Absent in every existing file: reads as never seen.
    assert_eq!(s.briefing_seen().unwrap(), None);
    s.set_briefing_seen(date(2026, 11, 27)).unwrap();
    assert_eq!(s.briefing_seen().unwrap(), Some(date(2026, 11, 27)));
    s.set_briefing_seen(date(2026, 11, 28)).unwrap();
    assert_eq!(s.briefing_seen().unwrap(), Some(date(2026, 11, 28)));
}

#[test]
fn last_briefing_at_roundtrip() {
    let (_d, s) = store();
    assert_eq!(s.last_briefing_at().unwrap(), None);
    s.set_last_briefing_at(ts(1_800_000_000)).unwrap();
    assert_eq!(s.last_briefing_at().unwrap(), Some(ts(1_800_000_000)));
    s.set_last_briefing_at(ts(1_800_000_999)).unwrap();
    assert_eq!(s.last_briefing_at().unwrap(), Some(ts(1_800_000_999)));
}
