//! The rollover rule: unfinished tasks from past days move to today.

use crate::task::{Task, TaskStatus};
use jiff::civil::Date;

/// Moves open tasks from days before `today` onto `today` and returns only the tasks it changed.
///
/// Each moved task gets `day = today` and `carried_over += 1` (once, however many days late).
/// Moved tasks are ordered by `(old day, old position)` and numbered from `first_free_position`
/// upward. Tasks that are not `Open`, or whose day is `today` or later, are left out of the result.
pub fn rollover(open_before_today: Vec<Task>, today: Date, first_free_position: u32) -> Vec<Task> {
    let mut moved: Vec<Task> = open_before_today
        .into_iter()
        .filter(|t| t.status == TaskStatus::Open && t.day < today)
        .collect();
    moved.sort_by_key(|t| (t.day, t.position));
    for (task, position) in moved.iter_mut().zip(first_free_position..) {
        task.day = today;
        task.carried_over += 1;
        task.position = position;
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use jiff::Timestamp;
    use proptest::collection::vec;
    use proptest::prelude::*;

    fn now() -> Timestamp {
        Timestamp::from_second(1_800_000_000).unwrap()
    }

    fn task_on(day: Date, position: u32) -> Task {
        Task::new("t", day, position, now()).unwrap()
    }

    #[test]
    fn moves_open_past_tasks_to_today_and_counts_once() {
        let t = task_on(date(2026, 11, 20), 0); // 7 days late
        let out = rollover(vec![t], date(2026, 11, 27), 3);
        assert_eq!(out[0].day, date(2026, 11, 27));
        assert_eq!(out[0].carried_over, 1);
        assert_eq!(out[0].position, 3);
    }

    #[test]
    fn ignores_done_dropped_and_future() {
        let mut done = task_on(date(2026, 11, 26), 0);
        done.complete(now());
        let mut dropped = task_on(date(2026, 11, 26), 1);
        dropped.drop_task();
        let future = task_on(date(2026, 11, 28), 0);
        let out = rollover(vec![done, dropped, future], date(2026, 11, 27), 0);
        assert!(out.is_empty());
    }

    #[test]
    fn ignores_tasks_already_on_today() {
        let t = task_on(date(2026, 11, 27), 0);
        assert!(rollover(vec![t], date(2026, 11, 27), 0).is_empty());
    }

    #[test]
    fn keeps_relative_order() {
        let a = task_on(date(2026, 11, 25), 1);
        let b = task_on(date(2026, 11, 26), 0);
        let c = task_on(date(2026, 11, 25), 0);
        let (ida, idb, idc) = (a.id, b.id, c.id);
        let out = rollover(vec![a, b, c], date(2026, 11, 27), 0);
        let ids: Vec<_> = out.iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![idc, ida, idb]);
        let positions: Vec<_> = out.iter().map(|t| t.position).collect();
        assert_eq!(positions, vec![0, 1, 2]);
    }

    #[test]
    fn only_moved_tasks_consume_positions() {
        let mut done = task_on(date(2026, 11, 25), 0);
        done.complete(now());
        let open = task_on(date(2026, 11, 25), 1);
        let out = rollover(vec![done, open], date(2026, 11, 27), 5);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].position, 5);
    }

    fn arb_task() -> impl Strategy<Value = Task> {
        (-21i64..=21, 0u8..3, 0u32..100, 0u32..5).prop_map(|(offset, status, position, carried)| {
            let day = date(2026, 11, 27)
                .checked_add(jiff::Span::new().days(offset))
                .unwrap();
            let mut t = Task::new("t", day, position, now()).unwrap();
            t.carried_over = carried;
            match status {
                0 => {}
                1 => t.complete(now()),
                _ => t.drop_task(),
            }
            t
        })
    }

    proptest! {
        #[test]
        fn idempotent(tasks in vec(arb_task(), 0..50)) {
            let today = date(2026, 11, 27);
            let once = rollover(tasks, today, 0);
            prop_assert!(rollover(once, today, 0).is_empty());
        }

        #[test]
        fn moves_exactly_the_open_past_tasks(tasks in vec(arb_task(), 0..50)) {
            let today = date(2026, 11, 27);
            let expected = tasks
                .iter()
                .filter(|t| t.status == TaskStatus::Open && t.day < today)
                .count();
            let out = rollover(tasks, today, 7);
            prop_assert_eq!(out.len(), expected);
            for (i, t) in out.iter().enumerate() {
                prop_assert_eq!(t.day, today);
                prop_assert_eq!(t.position, 7 + i as u32);
                prop_assert_eq!(t.status, TaskStatus::Open);
            }
        }
    }
}
