//! The task API: CRUD over `tasks` plus the `tasks_by_day` index, and the
//! once-per-app-day rollover.
//!
//! Every mutation touches the `tasks` row and its `tasks_by_day` entry in the
//! same write transaction, so the index can never disagree with the rows.

use daymark_core::{rollover, Task, TaskId, TaskStatus};
use jiff::civil::Date;
use jiff::Timestamp;
use redb::{ReadableDatabase, ReadableTable};

use crate::error::StoreError;
use crate::meta::{get_meta, set_meta};
use crate::schema::{DayKey, META, TASKS, TASKS_BY_DAY};
use crate::Store;

/// Meta key holding the last app day rollover ran for, a postcard `Date`.
const LAST_ROLLOVER_KEY: &str = "last_rollover_day";

type TasksTable<'a> = redb::Table<'a, &'static [u8], &'static [u8]>;
type IndexTable<'a> = redb::Table<'a, DayKey<'static>, ()>;

/// What [`Store::apply_rollover`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RolloverOutcome {
    /// Rollover had already run for this day (or a later one); nothing changed.
    AlreadyDone,
    /// Rollover ran and moved `moved` open tasks onto the new day.
    Rolled {
        /// How many tasks were carried over.
        moved: usize,
    },
}

/// `yyyymmdd` as an `i32`, the day component of the index key.
pub(crate) fn day_key(d: Date) -> i32 {
    i32::from(d.year()) * 10_000 + i32::from(d.month()) * 100 + i32::from(d.day())
}

fn decode(bytes: &[u8]) -> Result<Task, StoreError> {
    Ok(postcard::from_bytes(bytes)?)
}

fn not_found(id: TaskId) -> StoreError {
    StoreError::Db(format!("task {} not found", id.0))
}

fn dangling() -> StoreError {
    StoreError::Corrupt("day index entry without a task row".into())
}

fn load<T: ReadableTable<&'static [u8], &'static [u8]>>(
    tasks: &T,
    id: &[u8; 16],
) -> Result<Option<Task>, StoreError> {
    match tasks.get(&id[..])? {
        Some(g) => Ok(Some(decode(g.value())?)),
        None => Ok(None),
    }
}

/// Task ids from `from` to `to_inclusive` as `(position, id bytes)`, in index order.
fn ids_between<T: ReadableTable<DayKey<'static>, ()>>(
    index: &T,
    from: Date,
    to_inclusive: Date,
) -> Result<Vec<(u32, [u8; 16])>, StoreError> {
    let mut out = Vec::new();
    if from > to_inclusive {
        return Ok(out);
    }
    let (lo_id, hi_id) = ([0u8; 16], [255u8; 16]);
    let lo: DayKey = (day_key(from), 0, &lo_id);
    let hi: DayKey = (day_key(to_inclusive), u32::MAX, &hi_id);
    for entry in index.range(lo..=hi)? {
        let (k, _) = entry?;
        let (_, pos, id) = k.value();
        out.push((pos, *id));
    }
    Ok(out)
}

fn ids_on_day<T: ReadableTable<DayKey<'static>, ()>>(
    index: &T,
    day: Date,
) -> Result<Vec<[u8; 16]>, StoreError> {
    Ok(ids_between(index, day, day)?
        .into_iter()
        .map(|(_, id)| id)
        .collect())
}

fn load_all<T: ReadableTable<&'static [u8], &'static [u8]>>(
    tasks: &T,
    ids: &[(u32, [u8; 16])],
) -> Result<Vec<Task>, StoreError> {
    ids.iter()
        .map(|(_, id)| load(tasks, id)?.ok_or_else(dangling))
        .collect()
}

fn next_position_in<T: ReadableTable<DayKey<'static>, ()>>(
    index: &T,
    day: Date,
) -> Result<u32, StoreError> {
    Ok(ids_between(index, day, day)?
        .last()
        .map_or(0, |(pos, _)| pos.saturating_add(1)))
}

fn insert_clamped(order: &mut Vec<[u8; 16]>, id: [u8; 16], position: u32) {
    let at = usize::try_from(position).map_or(order.len(), |p| p.min(order.len()));
    order.insert(at, id);
}

/// Writes `t` and moves its index entry, replacing the old entry if the row
/// already existed. With `must_exist`, a missing row is an error.
fn put(
    tasks: &mut TasksTable,
    index: &mut IndexTable,
    t: &Task,
    must_exist: bool,
) -> Result<(), StoreError> {
    let id = t.id.0.as_bytes();
    match load(tasks, id)? {
        Some(old) => {
            index.remove((day_key(old.day), old.position, id))?;
        }
        None if must_exist => return Err(not_found(t.id)),
        None => {}
    }
    let bytes = postcard::to_allocvec(t)?;
    tasks.insert(&id[..], bytes.as_slice())?;
    index.insert((day_key(t.day), t.position, id), ())?;
    Ok(())
}

/// Gives the tasks in `order` positions `0..` on `day`, writing only the
/// ones that change.
fn renumber(
    tasks: &mut TasksTable,
    index: &mut IndexTable,
    day: Date,
    order: &[[u8; 16]],
) -> Result<(), StoreError> {
    for (pos, id) in (0u32..).zip(order) {
        let mut t = load(tasks, id)?.ok_or_else(dangling)?;
        if t.day != day || t.position != pos {
            t.day = day;
            t.position = pos;
            put(tasks, index, &t, true)?;
        }
    }
    Ok(())
}

impl Store {
    /// Stores a new task. An existing task with the same id is replaced.
    pub fn insert_task(&self, t: &Task) -> Result<(), StoreError> {
        let tx = self.db().begin_write()?;
        {
            let mut tasks = tx.open_table(TASKS)?;
            let mut index = tx.open_table(TASKS_BY_DAY)?;
            put(&mut tasks, &mut index, t, false)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Replaces a stored task, moving its index entry if `day` or `position`
    /// changed. Errors if the task does not exist.
    pub fn update_task(&self, t: &Task) -> Result<(), StoreError> {
        let tx = self.db().begin_write()?;
        {
            let mut tasks = tx.open_table(TASKS)?;
            let mut index = tx.open_table(TASKS_BY_DAY)?;
            put(&mut tasks, &mut index, t, true)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Changes a stored task in one write transaction: reads the current row, hands it to `f`,
    /// then writes the result back with its index entry, as [`Store::update_task`] does.
    ///
    /// `f` always sees the row as committed now, so a change made between a caller's earlier
    /// read and this call (the day tick's rollover, say) is kept rather than overwritten by a
    /// stale copy. If `f` fails, nothing is written and its error is returned. A missing task
    /// is an error and `f` is not called; so is changing the id. A new `day` or `position` is
    /// indexed but does not shift other tasks: use [`Store::move_task`] to move one. Returns
    /// the task as written.
    pub fn update_task_with<E: From<StoreError>>(
        &self,
        id: TaskId,
        f: impl FnOnce(&mut Task) -> Result<(), E>,
    ) -> Result<Task, E> {
        let tx = self.db().begin_write().map_err(StoreError::from)?;
        let task = {
            let mut tasks = tx.open_table(TASKS).map_err(StoreError::from)?;
            let mut index = tx.open_table(TASKS_BY_DAY).map_err(StoreError::from)?;
            let mut task = load(&tasks, id.0.as_bytes())?.ok_or_else(|| not_found(id))?;
            // Dropping `tx` without a commit aborts it.
            f(&mut task)?;
            if task.id != id {
                return Err(StoreError::Db(format!("task {} may not change its id", id.0)).into());
            }
            put(&mut tasks, &mut index, &task, true)?;
            task
        };
        tx.commit().map_err(StoreError::from)?;
        Ok(task)
    }

    /// The task with this id, if any.
    pub fn get_task(&self, id: TaskId) -> Result<Option<Task>, StoreError> {
        let rx = self.db().begin_read()?;
        load(&rx.open_table(TASKS)?, id.0.as_bytes())
    }

    /// All tasks on `day`, in position order, whatever their status.
    pub fn tasks_on(&self, day: Date) -> Result<Vec<Task>, StoreError> {
        self.tasks_between(day, day)
    }

    /// All tasks from `from` to `to_inclusive`, in (day, position) order.
    pub fn tasks_between(&self, from: Date, to_inclusive: Date) -> Result<Vec<Task>, StoreError> {
        let rx = self.db().begin_read()?;
        let index = rx.open_table(TASKS_BY_DAY)?;
        let tasks = rx.open_table(TASKS)?;
        load_all(&tasks, &ids_between(&index, from, to_inclusive)?)
    }

    /// The position a new task on `day` should take: highest plus one, or 0.
    pub fn next_position(&self, day: Date) -> Result<u32, StoreError> {
        let rx = self.db().begin_read()?;
        next_position_in(&rx.open_table(TASKS_BY_DAY)?, day)
    }

    /// Moves a task to `position` on `day`. Later tasks on the target day shift
    /// down, the gap on the old day closes, and positions stay contiguous on
    /// both days. A position past the end puts the task last.
    pub fn move_task(&self, id: TaskId, day: Date, position: u32) -> Result<(), StoreError> {
        let tx = self.db().begin_write()?;
        {
            let mut tasks = tx.open_table(TASKS)?;
            let mut index = tx.open_table(TASKS_BY_DAY)?;
            let key = *id.0.as_bytes();
            let moved = load(&tasks, &key)?.ok_or_else(|| not_found(id))?;
            let mut old_order = ids_on_day(&index, moved.day)?;
            old_order.retain(|i| *i != key);
            if moved.day == day {
                insert_clamped(&mut old_order, key, position);
                renumber(&mut tasks, &mut index, day, &old_order)?;
            } else {
                renumber(&mut tasks, &mut index, moved.day, &old_order)?;
                let mut order = ids_on_day(&index, day)?;
                insert_clamped(&mut order, key, position);
                renumber(&mut tasks, &mut index, day, &order)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Done tasks whose `completed_at` falls in `[from, to)`, oldest first.
    /// Scans every task; fine at to-do-list scale.
    pub fn completed_between(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<Vec<Task>, StoreError> {
        let rx = self.db().begin_read()?;
        let mut out = Vec::new();
        for entry in rx.open_table(TASKS)?.iter()? {
            let (_, v) = entry?;
            let t = decode(v.value())?;
            if t.status == TaskStatus::Done && t.completed_at.is_some_and(|c| c >= from && c < to) {
                out.push(t);
            }
        }
        out.sort_by_key(|t| t.completed_at);
        Ok(out)
    }

    /// The app day rollover last ran for, if it ever has.
    pub fn last_rollover_day(&self) -> Result<Option<Date>, StoreError> {
        get_meta(&self.db().begin_read()?, LAST_ROLLOVER_KEY)
    }

    /// Carries open tasks from earlier days onto `today`, once per app day.
    ///
    /// Runs in a single write transaction: the check against the recorded
    /// day, the task and index writes, and the new recorded day commit
    /// together or not at all. If rollover already ran for `today` or a later
    /// day (including a clock that moved backwards), nothing changes.
    pub fn apply_rollover(&self, today: Date) -> Result<RolloverOutcome, StoreError> {
        let tx = self.db().begin_write()?;
        let last: Option<Date> = {
            let meta = tx.open_table(META)?;
            let stored = meta.get(LAST_ROLLOVER_KEY)?;
            match stored {
                Some(g) => Some(postcard::from_bytes(g.value())?),
                None => None,
            }
        };
        if last.is_some_and(|d| d >= today) {
            return Ok(RolloverOutcome::AlreadyDone);
        }
        let moved = {
            let mut tasks = tx.open_table(TASKS)?;
            let mut index = tx.open_table(TASKS_BY_DAY)?;
            let zero = [0u8; 16];
            let before: DayKey = (day_key(today), 0, &zero);
            let mut ids = Vec::new();
            for entry in index.range(..before)? {
                let (k, _) = entry?;
                let (_, pos, id) = k.value();
                ids.push((pos, *id));
            }
            let open: Vec<Task> = load_all(&tasks, &ids)?
                .into_iter()
                .filter(|t| t.status == TaskStatus::Open)
                .collect();
            let first_free = next_position_in(&index, today)?;
            let moved = rollover(open, today, first_free);
            for t in &moved {
                put(&mut tasks, &mut index, t, true)?;
            }
            moved.len()
        };
        set_meta(&tx, LAST_ROLLOVER_KEY, &today)?;
        tx.commit()?;
        Ok(RolloverOutcome::Rolled { moved })
    }
}
