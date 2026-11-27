//! Table definitions for schema v1.
//!
//! Values are postcard-encoded bytes. Keys:
//!
//! - `tasks`: the task id's 16 UUID bytes.
//! - `tasks_by_day`: an index, [`DayKey`] = `(day, position, id bytes)` with
//!   `day` encoded as `yyyymmdd` in an `i32`. redb orders tuple keys
//!   element by element, so a range scan yields tasks sorted by
//!   (day, position, id) with no extra sorting. The value is empty.
//! - `briefings`: the day as ISO text `YYYY-MM-DD`.
//! - `github_cache`: a caller-chosen text key.
//! - `meta`: a text key (`schema_version`, ...).

use redb::TableDefinition;

/// Key of the `tasks_by_day` index: `(yyyymmdd, position, task id bytes)`.
pub type DayKey<'a> = (i32, u32, &'a [u8; 16]);

/// Task id bytes to postcard-encoded `Task`.
pub const TASKS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("tasks");
/// Day index; see the module docs for the key layout.
pub const TASKS_BY_DAY: TableDefinition<DayKey<'static>, ()> = TableDefinition::new("tasks_by_day");
/// ISO date to postcard-encoded `Briefing`.
pub const BRIEFINGS: TableDefinition<&str, &[u8]> = TableDefinition::new("briefings");
/// Cache key to postcard-encoded cached GitHub data.
pub const GITHUB_CACHE: TableDefinition<&str, &[u8]> = TableDefinition::new("github_cache");
/// Metadata key to postcard-encoded value.
pub const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
