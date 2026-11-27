//! Daymark domain types and pure logic (no I/O, no UI).
#![warn(missing_docs)]

pub mod settings;
pub mod task;
pub mod time;

pub use settings::{Settings, SettingsError, WatchedRepo};
pub use task::{Task, TaskError, TaskId, TaskStatus};
pub use time::{app_day, day_start_instant, Clock, DayStart, FakeClock, SystemClock};
