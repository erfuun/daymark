//! Public-API tests for the task API and rollover.

use std::collections::HashMap;

use daymark_core::{Task, TaskId, TaskStatus};
use daymark_store::{RolloverOutcome, Store, StoreError};
use jiff::civil::{date, Date};
use jiff::Timestamp;
use proptest::prelude::*;

fn store() -> (tempfile::TempDir, Store) {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&d.path().join("x.redb")).unwrap();
    (d, s)
}

fn ts(secs: i64) -> Timestamp {
    Timestamp::from_second(secs).unwrap()
}

fn task(title: &str, day: Date, position: u32) -> Task {
    Task::new(title, day, position, ts(1_800_000_000)).unwrap()
}

fn titles(tasks: &[Task]) -> Vec<&str> {
    tasks.iter().map(|t| t.title.as_str()).collect()
}

fn positions(tasks: &[Task]) -> Vec<u32> {
    tasks.iter().map(|t| t.position).collect()
}

#[test]
fn insert_get_roundtrip() {
    let (_d, s) = store();
    let mut t = task("write docs", date(2026, 11, 27), 0);
    t.notes = Some("n".into());
    t.link = Some("https://example.com".into());
    s.insert_task(&t).unwrap();
    assert_eq!(s.get_task(t.id).unwrap(), Some(t));
    assert_eq!(s.get_task(TaskId::new()).unwrap(), None);
}

#[test]
fn tasks_on_orders_by_position() {
    let (_d, s) = store();
    let day = date(2026, 11, 27);
    for (title, pos) in [("two", 2), ("zero", 0), ("one", 1)] {
        s.insert_task(&task(title, day, pos)).unwrap();
    }
    assert_eq!(titles(&s.tasks_on(day).unwrap()), ["zero", "one", "two"]);
}

#[test]
fn update_changing_day_moves_index() {
    let (_d, s) = store();
    let mut t = task("a", date(2026, 11, 27), 0);
    s.insert_task(&t).unwrap();
    t.day = date(2026, 11, 28);
    s.update_task(&t).unwrap();
    assert!(s.tasks_on(date(2026, 11, 27)).unwrap().is_empty());
    assert_eq!(s.tasks_on(date(2026, 11, 28)).unwrap(), vec![t]);
}

#[test]
fn update_missing_task_errors() {
    let (_d, s) = store();
    assert!(s.update_task(&task("a", date(2026, 11, 27), 0)).is_err());
}

#[test]
fn update_task_with_sees_the_fresh_row() {
    let (_d, s) = store();
    let (d27, d28) = (date(2026, 11, 27), date(2026, 11, 28));
    let stale = task("a", d27, 0);
    s.insert_task(&stale).unwrap();
    // Rollover commits after a caller read the row, as the day tick can.
    s.apply_rollover(d28).unwrap();
    let updated = s
        .update_task_with(stale.id, |t| {
            assert_eq!((t.day, t.position, t.carried_over), (d28, 0, 1));
            t.title = "renamed".into();
            Ok::<_, StoreError>(())
        })
        .unwrap();
    assert_eq!((updated.day, updated.carried_over), (d28, 1));
    assert!(
        s.tasks_on(d27).unwrap().is_empty(),
        "nothing re-inserted on D-1"
    );
    assert_eq!(s.tasks_on(d28).unwrap(), vec![updated.clone()]);
    assert_eq!(s.get_task(stale.id).unwrap(), Some(updated));
}

#[test]
fn update_task_with_writes_nothing_when_the_closure_fails() {
    let (_d, s) = store();
    let t = task("a", date(2026, 11, 27), 0);
    s.insert_task(&t).unwrap();
    let err = s
        .update_task_with(t.id, |row| {
            row.title = "half done".into();
            Err(StoreError::Db("refused".into()))
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::Db(m) if m == "refused"));
    assert_eq!(s.get_task(t.id).unwrap(), Some(t));
}

#[test]
fn update_task_with_missing_task_errors() {
    let (_d, s) = store();
    let mut called = false;
    let got = s.update_task_with(TaskId::new(), |_| {
        called = true;
        Ok::<_, StoreError>(())
    });
    assert!(got.is_err());
    assert!(!called);
}

#[test]
fn update_task_with_keeps_the_index_when_the_day_changes() {
    let (_d, s) = store();
    let (d27, d28) = (date(2026, 11, 27), date(2026, 11, 28));
    let t = task("a", d27, 0);
    s.insert_task(&t).unwrap();
    s.update_task_with(t.id, |row| {
        row.day = d28;
        Ok::<_, StoreError>(())
    })
    .unwrap();
    assert!(s.tasks_on(d27).unwrap().is_empty());
    assert_eq!(titles(&s.tasks_on(d28).unwrap()), ["a"]);
}

#[test]
fn next_position_and_between() {
    let (_d, s) = store();
    let (d27, d28, d29) = (date(2026, 11, 27), date(2026, 11, 28), date(2026, 11, 29));
    assert_eq!(s.next_position(d27).unwrap(), 0);
    s.insert_task(&task("a", d27, 0)).unwrap();
    s.insert_task(&task("b", d27, 1)).unwrap();
    s.insert_task(&task("c", d28, 0)).unwrap();
    s.insert_task(&task("d", d29, 0)).unwrap();
    assert_eq!(s.next_position(d27).unwrap(), 2);
    assert_eq!(s.next_position(d28).unwrap(), 1);
    let got = s.tasks_between(d27, d28).unwrap();
    assert_eq!(titles(&got), ["a", "b", "c"]);
}

#[test]
fn move_task_keeps_positions_contiguous() {
    let (_d, s) = store();
    let day = date(2026, 11, 27);
    let (a, b, c) = (task("A", day, 0), task("B", day, 1), task("C", day, 2));
    for t in [&a, &b, &c] {
        s.insert_task(t).unwrap();
    }
    s.move_task(c.id, day, 0).unwrap();
    let got = s.tasks_on(day).unwrap();
    assert_eq!(titles(&got), ["C", "A", "B"]);
    assert_eq!(positions(&got), [0, 1, 2]);
}

#[test]
fn move_task_across_days_closes_gap_and_clamps() {
    let (_d, s) = store();
    let (d27, d28) = (date(2026, 11, 27), date(2026, 11, 28));
    let (a, b, c) = (task("A", d27, 0), task("B", d27, 1), task("C", d27, 2));
    let (x, y) = (task("X", d28, 0), task("Y", d28, 1));
    for t in [&a, &b, &c, &x, &y] {
        s.insert_task(t).unwrap();
    }
    s.move_task(a.id, d28, 1).unwrap();
    let old = s.tasks_on(d27).unwrap();
    assert_eq!(titles(&old), ["B", "C"]);
    assert_eq!(positions(&old), [0, 1]);
    let new = s.tasks_on(d28).unwrap();
    assert_eq!(titles(&new), ["X", "A", "Y"]);
    assert_eq!(positions(&new), [0, 1, 2]);
    assert_eq!(s.get_task(a.id).unwrap().unwrap().day, d28);
    // A position past the end lands at the end.
    s.move_task(b.id, d28, 99).unwrap();
    let new = s.tasks_on(d28).unwrap();
    assert_eq!(titles(&new), ["X", "A", "Y", "B"]);
    assert_eq!(positions(&new), [0, 1, 2, 3]);
    // Moving within a day to the end also clamps.
    s.move_task(x.id, d28, 99).unwrap();
    assert_eq!(titles(&s.tasks_on(d28).unwrap()), ["A", "Y", "B", "X"]);
}

#[test]
fn completed_between_half_open() {
    let (_d, s) = store();
    let day = date(2026, 11, 27);
    let (t0, t1) = (ts(1_800_000_000), ts(1_800_000_100));
    let mut a = task("a", day, 0);
    a.status = TaskStatus::Done;
    a.completed_at = Some(t0);
    let mut b = task("b", day, 1);
    b.status = TaskStatus::Done;
    b.completed_at = Some(t1);
    let open = task("c", day, 2);
    for t in [&a, &b, &open] {
        s.insert_task(t).unwrap();
    }
    assert_eq!(titles(&s.completed_between(t0, t1).unwrap()), ["a"]);
    let both = s.completed_between(t0, ts(1_800_000_101)).unwrap();
    assert_eq!(titles(&both), ["a", "b"]);
}

#[test]
fn rollover_moves_once() {
    let (_d, s) = store();
    let mut done = task("done", date(2026, 11, 25), 1);
    done.status = TaskStatus::Done;
    done.completed_at = Some(ts(1_800_000_000));
    s.insert_task(&task("old open", date(2026, 11, 25), 0))
        .unwrap();
    s.insert_task(&done).unwrap();
    s.insert_task(&task("today", date(2026, 11, 27), 0))
        .unwrap();
    assert_eq!(s.last_rollover_day().unwrap(), None);
    assert_eq!(
        s.apply_rollover(date(2026, 11, 27)).unwrap(),
        RolloverOutcome::Rolled { moved: 1 }
    );
    assert_eq!(
        s.apply_rollover(date(2026, 11, 27)).unwrap(),
        RolloverOutcome::AlreadyDone
    );
    let today = s.tasks_on(date(2026, 11, 27)).unwrap();
    assert_eq!(today.len(), 2);
    assert_eq!(today[1].carried_over, 1);
    assert_eq!(today[1].position, 1);
    assert_eq!(s.last_rollover_day().unwrap(), Some(date(2026, 11, 27)));
    // The done task stays where it was.
    let old = s.tasks_on(date(2026, 11, 25)).unwrap();
    assert_eq!(titles(&old), ["done"]);
}

#[test]
fn rollover_clock_backwards_is_noop() {
    let (_d, s) = store();
    s.apply_rollover(date(2026, 11, 27)).unwrap();
    s.insert_task(&task("older", date(2026, 11, 24), 0))
        .unwrap();
    assert_eq!(
        s.apply_rollover(date(2026, 11, 26)).unwrap(),
        RolloverOutcome::AlreadyDone
    );
    assert_eq!(s.tasks_on(date(2026, 11, 24)).unwrap().len(), 1);
    assert_eq!(s.last_rollover_day().unwrap(), Some(date(2026, 11, 27)));
}

#[derive(Debug, Clone)]
enum Op {
    Insert { day: u8 },
    Update { idx: usize, day: u8, pos: u32 },
    Move { idx: usize, day: u8, pos: u32 },
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0u8..3).prop_map(|day| Op::Insert { day }),
        (any::<usize>(), 0u8..3, 0u32..6).prop_map(|(idx, day, pos)| Op::Update { idx, day, pos }),
        (any::<usize>(), 0u8..3, 0u32..8).prop_map(|(idx, day, pos)| Op::Move { idx, day, pos }),
    ]
}

fn day_of(n: u8) -> Date {
    date(2026, 11, 27 + i8::try_from(n).unwrap())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Every stored task appears exactly once in the day index, at its own
    /// (day, position), and the index holds nothing else.
    #[test]
    fn index_consistent_after_random_ops(ops in proptest::collection::vec(op(), 1..14)) {
        let (_d, s) = store();
        let mut ids: Vec<TaskId> = Vec::new();
        for op in ops {
            match op {
                Op::Insert { day } => {
                    let d = day_of(day);
                    let t = task("t", d, s.next_position(d).unwrap());
                    ids.push(t.id);
                    s.insert_task(&t).unwrap();
                }
                Op::Update { idx, day, pos } if !ids.is_empty() => {
                    let id = ids[idx % ids.len()];
                    let mut t = s.get_task(id).unwrap().unwrap();
                    t.day = day_of(day);
                    t.position = pos;
                    s.update_task(&t).unwrap();
                }
                Op::Move { idx, day, pos } if !ids.is_empty() => {
                    s.move_task(ids[idx % ids.len()], day_of(day), pos).unwrap();
                }
                _ => {}
            }
        }
        let mut indexed: HashMap<TaskId, Vec<(Date, u32)>> = HashMap::new();
        for n in 0..3 {
            for t in s.tasks_on(day_of(n)).unwrap() {
                indexed.entry(t.id).or_default().push((t.day, t.position));
            }
        }
        prop_assert_eq!(indexed.len(), ids.len());
        for id in ids {
            let t = s.get_task(id).unwrap().unwrap();
            prop_assert_eq!(indexed.get(&id), Some(&vec![(t.day, t.position)]));
        }
    }
}
