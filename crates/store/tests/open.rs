//! Public-API tests for opening the store. Tests that need crate internals
//! (forcing a schema version, inspecting tables) live in `src/tests.rs`.

use std::fs;
use std::path::Path;

use daymark_core::{Task, TaskStatus};
use daymark_store::{Store, StoreError, SCHEMA_VERSION};
use jiff::civil::{date, Date};
use jiff::Timestamp;

fn db_path(dir: &tempfile::TempDir) -> std::path::PathBuf {
    dir.path().join("x.redb")
}

fn backups(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".bak-"))
        .collect()
}

#[test]
fn fresh_db_is_current_version() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&db_path(&d)).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
}

#[test]
fn fresh_db_makes_no_backup() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&db_path(&d)).unwrap();
    drop(s);
    assert!(backups(d.path()).is_empty());
}

#[test]
fn reopen_keeps_version() {
    let d = tempfile::tempdir().unwrap();
    let p = db_path(&d);
    drop(Store::open(&p).unwrap());
    let s = Store::open(&p).unwrap();
    assert_eq!(s.schema_version().unwrap(), 1);
    drop(s);
    assert!(backups(d.path()).is_empty());
}

#[test]
fn second_open_returns_locked() {
    let d = tempfile::tempdir().unwrap();
    let p = db_path(&d);
    let a = Store::open(&p).unwrap();
    assert!(matches!(Store::open(&p), Err(StoreError::Locked)));
    drop(a);
    // The lock is released once the first handle is gone.
    Store::open(&p).unwrap();
}

const FIXTURE_DAY: (i16, i8, i8) = (2026, 11, 27);

fn fixture_day() -> Date {
    date(FIXTURE_DAY.0, FIXTURE_DAY.1, FIXTURE_DAY.2)
}

#[test]
fn opens_v1_fixture() {
    let d = tempfile::tempdir().unwrap();
    let p = db_path(&d);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.redb");
    fs::copy(fixture, &p).unwrap();
    let s = Store::open(&p).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    let tasks = s.tasks_on(fixture_day()).unwrap();
    assert_eq!(tasks.len(), 2);
    let open = &tasks[0];
    assert_eq!(open.title, "Fixture task");
    assert_eq!(open.notes.as_deref(), Some("Fixture notes"));
    assert_eq!(open.link.as_deref(), Some("https://example.com/fixture"));
    assert_eq!(
        (open.status, open.position, open.carried_over),
        (TaskStatus::Open, 0, 0)
    );
    assert_eq!(open.completed_at, None);
    let done = &tasks[1];
    assert_eq!(done.title, "Fixture done task");
    assert_eq!((done.status, done.position), (TaskStatus::Done, 1));
    assert_eq!(
        done.completed_at,
        Some(Timestamp::from_second(1_800_000_500).unwrap())
    );
    assert_eq!(s.get_task(open.id).unwrap().as_ref(), Some(open));
    assert_eq!(s.get_task(done.id).unwrap().as_ref(), Some(done));
    assert_eq!(s.last_rollover_day().unwrap(), Some(fixture_day()));
    let from = Timestamp::from_second(1_800_000_000).unwrap();
    let to = Timestamp::from_second(1_800_001_000).unwrap();
    assert_eq!(s.completed_between(from, to).unwrap(), vec![done.clone()]);
}

/// Regenerates the frozen v1 fixture. Refuses to overwrite an existing file
/// unless `DAYMARK_REGEN_FIXTURE=1`, so a stray `--ignored` run cannot change
/// it. Run with:
///   DAYMARK_REGEN_FIXTURE=1 cargo test -p daymark-store -- --ignored generate_fixture_v1
///
/// The fixture holds an open task (notes and link), a done task
/// (`completed_at`) and `last_rollover_day`. It has no briefing yet: the briefing
/// API arrives in Task 8, which must extend this fixture only through a new
/// version (v1 stays frozen once committed).
#[test]
#[ignore = "run manually to (re)generate tests/fixtures/v1.redb"]
fn generate_fixture_v1() {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.redb");
    if target.exists() {
        assert_eq!(
            std::env::var("DAYMARK_REGEN_FIXTURE").as_deref(),
            Ok("1"),
            "{} exists; set DAYMARK_REGEN_FIXTURE=1 to overwrite it",
            target.display()
        );
        fs::remove_file(&target).unwrap();
    }
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    let s = Store::open(&target).unwrap();
    let created = Timestamp::from_second(1_800_000_000).unwrap();
    let mut open = Task::new("Fixture task", fixture_day(), 0, created).unwrap();
    open.notes = Some("Fixture notes".into());
    open.link = Some("https://example.com/fixture".into());
    s.insert_task(&open).unwrap();
    let mut done = Task::new("Fixture done task", fixture_day(), 1, created).unwrap();
    done.status = TaskStatus::Done;
    done.completed_at = Some(Timestamp::from_second(1_800_000_500).unwrap());
    s.insert_task(&done).unwrap();
    // Records last_rollover_day in meta; nothing is before the fixture day.
    s.apply_rollover(fixture_day()).unwrap();
}
