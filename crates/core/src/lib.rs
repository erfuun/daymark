//! Daymark domain types and pure logic (no I/O, no UI).
#![warn(missing_docs)]

pub mod briefing;
pub mod github;
pub mod rollover;
pub mod settings;
pub mod task;
pub mod time;

pub use briefing::{briefing_markdown, build_briefing, Briefing, BriefingInput, TaskLine};
pub use github::{
    BoardSnapshot, CiState, DeployStatus, ItemKind, MergedPr, PullRequest, RepoRef, ReviewState,
    RunConclusion, RunStatus, WaitReason, WorkItem, WorkflowRun,
};
pub use rollover::rollover;
pub use settings::{Settings, SettingsError, WatchedRepo};
pub use task::{Task, TaskError, TaskId, TaskStatus};
pub use time::{app_day, day_start_instant, Clock, DayStart, FakeClock, SystemClock};
