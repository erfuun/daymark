//! The task type.

use jiff::{civil::Date, Timestamp};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Unique task identifier (UUID v7, so ids sort by creation time).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TaskId(pub Uuid);

impl TaskId {
    /// Generates a new time-ordered id.
    pub fn new() -> Self {
        TaskId(Uuid::now_v7())
    }
}

impl Default for TaskId {
    fn default() -> Self {
        Self::new()
    }
}

/// Lifecycle state of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    /// Not finished yet.
    Open,
    /// Completed.
    Done,
    /// Abandoned on purpose.
    Dropped,
}

/// Errors creating or editing a task.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TaskError {
    /// The title was empty after trimming.
    #[error("task title is empty")]
    EmptyTitle,
}

/// A single task on a given app day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// Identifier.
    pub id: TaskId,
    /// Single-line title.
    pub title: String,
    /// Optional free-form notes.
    pub notes: Option<String>,
    /// Optional link (URL) related to the task.
    pub link: Option<String>,
    /// The app day the task belongs to.
    pub day: Date,
    /// Current status.
    pub status: TaskStatus,
    /// When the task was created.
    pub created_at: Timestamp,
    /// When the task was completed, if it is done.
    pub completed_at: Option<Timestamp>,
    /// How many times the task was carried over from a previous day.
    pub carried_over: u32,
    /// Sort position within its day.
    pub position: u32,
}

impl Task {
    /// Creates an open task. The title is trimmed and inner whitespace collapsed to single spaces.
    pub fn new(title: &str, day: Date, position: u32, now: Timestamp) -> Result<Task, TaskError> {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            return Err(TaskError::EmptyTitle);
        }
        Ok(Task {
            id: TaskId::new(),
            title,
            notes: None,
            link: None,
            day,
            status: TaskStatus::Open,
            created_at: now,
            completed_at: None,
            carried_over: 0,
            position,
        })
    }

    /// Marks the task done at `now`.
    pub fn complete(&mut self, now: Timestamp) {
        self.status = TaskStatus::Done;
        self.completed_at = Some(now);
    }

    /// Reopens the task and clears its completion time.
    pub fn reopen(&mut self) {
        self.status = TaskStatus::Open;
        self.completed_at = None;
    }

    /// Marks the task dropped (named to avoid clashing with `Drop`).
    pub fn drop_task(&mut self) {
        self.status = TaskStatus::Dropped;
        self.completed_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::{date, Date};
    use jiff::Timestamp;

    fn ts() -> Timestamp {
        Timestamp::from_second(1_800_000_000).unwrap()
    }
    fn d() -> Date {
        date(2026, 11, 27)
    }

    #[test]
    fn new_task_trims_and_collapses_whitespace() {
        let t = Task::new("  fix\n  CI \t now ", d(), 0, ts()).unwrap();
        assert_eq!(t.title, "fix CI now");
        assert_eq!(t.status, TaskStatus::Open);
        assert_eq!(t.carried_over, 0);
    }
    #[test]
    fn empty_title_rejected() {
        assert_eq!(Task::new(" \n ", d(), 0, ts()), Err(TaskError::EmptyTitle));
    }
    #[test]
    fn complete_sets_completed_at_and_reopen_clears_it() {
        let mut t = Task::new("x", d(), 0, ts()).unwrap();
        t.complete(ts());
        assert_eq!(t.status, TaskStatus::Done);
        assert_eq!(t.completed_at, Some(ts()));
        t.reopen();
        assert_eq!(t.status, TaskStatus::Open);
        assert_eq!(t.completed_at, None);
    }
    #[test]
    fn drop_task_marks_dropped() {
        let mut t = Task::new("x", d(), 0, ts()).unwrap();
        t.drop_task();
        assert_eq!(t.status, TaskStatus::Dropped);
    }
}
