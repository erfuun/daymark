//! Crate-internal tests: they need `open_with`, raw tables and meta writes.

use std::fs;

use redb::{ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};

use crate::meta::{get_meta, set_meta, SCHEMA_VERSION_KEY};
use crate::migrate::{open_with, Migration, MIGRATIONS};
use crate::schema::TASKS;
use crate::{Store, StoreError, SCHEMA_VERSION};

const DUMMY: TableDefinition<&str, &[u8]> = TableDefinition::new("dummy_v2");

fn m1_test(tx: &redb::WriteTransaction) -> Result<(), StoreError> {
    tx.open_table(DUMMY)?;
    Ok(())
}

#[test]
fn migrations_match_schema_version() {
    assert_eq!(MIGRATIONS.len() as u32, SCHEMA_VERSION);
}

#[test]
fn newer_schema_refuses() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("x.redb");
    let s = Store::open(&p).unwrap();
    let tx = s.db().begin_write().unwrap();
    set_meta(&tx, SCHEMA_VERSION_KEY, &99u32).unwrap();
    tx.commit().unwrap();
    drop(s);
    match Store::open(&p) {
        Err(StoreError::NewerSchema { found, supported }) => {
            assert_eq!((found, supported), (99, 1));
        }
        other => panic!("expected NewerSchema, got {:?}", other.map(|_| ())),
    }
    assert!(
        !d.path().join("x.redb.bak-v99").exists(),
        "a newer file must be left untouched"
    );
}

#[test]
fn migration_from_older_version_backs_up_first() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("x.redb");
    drop(Store::open(&p).unwrap());
    let two: [Migration; 2] = [MIGRATIONS[0], m1_test];
    let s = open_with(&p, &two).unwrap();
    assert!(d.path().join("x.redb.bak-v1").exists());
    assert_eq!(s.schema_version().unwrap(), 2);
    // The new table exists after migration.
    let rx = s.db().begin_read().unwrap();
    rx.open_table(DUMMY).unwrap();
    drop(rx);
    drop(s);
    // The backup is still a version-1 file.
    let bak = d.path().join("x.redb.bak-v1");
    let copy = d.path().join("probe.redb");
    fs::copy(&bak, &copy).unwrap();
    assert_eq!(Store::open(&copy).unwrap().schema_version().unwrap(), 1);
}

#[test]
fn aborted_write_leaves_nothing() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("x.redb");
    let s = Store::open(&p).unwrap();
    {
        let tx = s.db().begin_write().unwrap();
        {
            let mut t = tx.open_table(TASKS).unwrap();
            t.insert(&[7u8; 16][..], &b"x"[..]).unwrap();
        }
        // Dropped without commit.
    }
    drop(s);
    let s = Store::open(&p).unwrap();
    let rx = s.db().begin_read().unwrap();
    assert_eq!(rx.open_table(TASKS).unwrap().len().unwrap(), 0);
}

#[test]
fn meta_round_trips() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&d.path().join("x.redb")).unwrap();
    let tx = s.db().begin_write().unwrap();
    set_meta(&tx, "k", &vec![1u8, 2, 3]).unwrap();
    tx.commit().unwrap();
    let rx = s.db().begin_read().unwrap();
    assert_eq!(get_meta::<Vec<u8>>(&rx, "k").unwrap(), Some(vec![1, 2, 3]));
    assert_eq!(get_meta::<Vec<u8>>(&rx, "missing").unwrap(), None);
}

#[test]
fn tasks_by_day_orders_by_day_position_id() {
    use crate::schema::TASKS_BY_DAY;
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&d.path().join("x.redb")).unwrap();
    let (a, b, c) = ([1u8; 16], [2u8; 16], [3u8; 16]);
    let tx = s.db().begin_write().unwrap();
    {
        let mut t = tx.open_table(TASKS_BY_DAY).unwrap();
        t.insert((20261128, 2, &a), ()).unwrap();
        t.insert((20261128, 1, &c), ()).unwrap();
        t.insert((20261128, 1, &b), ()).unwrap();
        t.insert((20261127, 9, &a), ()).unwrap();
    }
    tx.commit().unwrap();
    let rx = s.db().begin_read().unwrap();
    let t = rx.open_table(TASKS_BY_DAY).unwrap();
    let keys: Vec<(i32, u32, u8)> = t
        .iter()
        .unwrap()
        .map(|r| {
            let (k, _) = r.unwrap();
            let (day, pos, id) = k.value();
            (day, pos, id[0])
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            (20261127, 9, 1),
            (20261128, 1, 2),
            (20261128, 1, 3),
            (20261128, 2, 1)
        ]
    );
}

fn m1_writes_then_fails(tx: &redb::WriteTransaction) -> Result<(), StoreError> {
    let mut t = tx.open_table(DUMMY)?;
    t.insert("k", &b"v"[..])?;
    Err(StoreError::Db("boom".into()))
}

#[test]
fn failed_migration_step_keeps_previous_version() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("x.redb");
    drop(Store::open(&p).unwrap());
    let steps: [Migration; 2] = [MIGRATIONS[0], m1_writes_then_fails];
    match open_with(&p, &steps) {
        Err(StoreError::Db(m)) => assert_eq!(m, "boom"),
        other => panic!("expected Db(boom), got {:?}", other.map(|_| ())),
    }
    let s = Store::open(&p).unwrap();
    assert_eq!(s.schema_version().unwrap(), 1);
    let rx = s.db().begin_read().unwrap();
    assert!(
        rx.open_table(DUMMY).is_err(),
        "the failed step's table must not exist"
    );
}
