//! Public-API tests for opening the store. Tests that need crate internals
//! (forcing a schema version, inspecting tables) live in `src/tests.rs`.

use std::fs;
use std::path::Path;

use daymark_store::{Store, StoreError, SCHEMA_VERSION};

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

#[test]
#[ignore = "enabled in Task 7"]
fn opens_v1_fixture() {
    // Enabled in Task 7, once the task API exists and `generate_fixture_v1`
    // has produced tests/fixtures/v1.redb.
    let d = tempfile::tempdir().unwrap();
    let p = db_path(&d);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.redb");
    fs::copy(fixture, &p).unwrap();
    let s = Store::open(&p).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    // Task 7: assert the fixture task and briefing are readable.
}

#[test]
#[ignore = "run in Task 7 once the task API exists"]
fn generate_fixture_v1() {
    // Task 7 extends this to write one task, one briefing and meta, then run:
    //   cargo test -p daymark-store -- --ignored generate_fixture_v1
    // For now it writes the meta-only v1 file so the fixture path exists.
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.redb");
    let _ = fs::remove_file(&target);
    drop(Store::open(&target).unwrap());
}
