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

mod index_invariant {
    use std::collections::BTreeSet;

    use daymark_core::{Task, TaskId};
    use jiff::civil::{date, Date};
    use jiff::Timestamp;
    use proptest::prelude::*;
    use redb::{ReadableDatabase, ReadableTable};

    use crate::schema::{TASKS, TASKS_BY_DAY};
    use crate::tasks::day_key;
    use crate::Store;

    /// The index must hold exactly one key per task row, equal to the key
    /// derived from that row's own day, position and id.
    fn assert_index_exact(s: &Store) {
        let rx = s.db().begin_read().unwrap();
        let mut expected = BTreeSet::new();
        for e in rx.open_table(TASKS).unwrap().iter().unwrap() {
            let (_, v) = e.unwrap();
            let t: Task = postcard::from_bytes(v.value()).unwrap();
            expected.insert((day_key(t.day), t.position, *t.id.0.as_bytes()));
        }
        let mut actual = BTreeSet::new();
        let mut count = 0;
        for e in rx.open_table(TASKS_BY_DAY).unwrap().iter().unwrap() {
            let (k, _) = e.unwrap();
            let (d, p, id) = k.value();
            actual.insert((d, p, *id));
            count += 1;
        }
        assert_eq!(count, actual.len(), "duplicate index keys");
        assert_eq!(actual, expected);
    }

    fn day_of(n: u8) -> Date {
        date(2026, 11, 27 + i8::try_from(n).unwrap())
    }

    fn task(day: Date, pos: u32) -> Task {
        Task::new(
            "t",
            day,
            pos,
            Timestamp::from_second(1_800_000_000).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn reinserting_same_id_leaves_one_entry_at_second_day() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("x.redb")).unwrap();
        let mut t = task(day_of(0), 0);
        s.insert_task(&t).unwrap();
        t.day = day_of(1);
        t.position = 3;
        s.insert_task(&t).unwrap();
        assert_index_exact(&s);
        assert!(s.tasks_on(day_of(0)).unwrap().is_empty());
        assert_eq!(s.tasks_on(day_of(1)).unwrap(), vec![t]);
    }

    #[derive(Debug, Clone)]
    enum Op {
        Insert(u8),
        Update(usize, u8, u32),
        Move(usize, u8, u32),
        Rollover(u8),
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            (0u8..3).prop_map(Op::Insert),
            (any::<usize>(), 0u8..3, 0u32..6).prop_map(|(i, d, p)| Op::Update(i, d, p)),
            (any::<usize>(), 0u8..3, 0u32..8).prop_map(|(i, d, p)| Op::Move(i, d, p)),
            (0u8..3).prop_map(Op::Rollover),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn index_keys_match_rows_after_random_ops(ops in proptest::collection::vec(op(), 1..14)) {
            let d = tempfile::tempdir().unwrap();
            let s = Store::open(&d.path().join("x.redb")).unwrap();
            let mut ids: Vec<TaskId> = Vec::new();
            for op in ops {
                match op {
                    Op::Insert(day) => {
                        let t = task(day_of(day), s.next_position(day_of(day)).unwrap());
                        ids.push(t.id);
                        s.insert_task(&t).unwrap();
                    }
                    Op::Update(i, day, pos) if !ids.is_empty() => {
                        let mut t = s.get_task(ids[i % ids.len()]).unwrap().unwrap();
                        t.day = day_of(day);
                        t.position = pos;
                        s.update_task(&t).unwrap();
                    }
                    Op::Move(i, day, pos) if !ids.is_empty() => {
                        s.move_task(ids[i % ids.len()], day_of(day), pos).unwrap();
                    }
                    Op::Rollover(day) => {
                        s.apply_rollover(day_of(day)).unwrap();
                    }
                    _ => {}
                }
                assert_index_exact(&s);
            }
        }
    }
}

#[test]
fn garbage_board_cache_is_miss() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(&d.path().join("x.redb")).unwrap();
    let tx = s.db().begin_write().unwrap();
    {
        let mut t = tx.open_table(crate::schema::GITHUB_CACHE).unwrap();
        t.insert("board.v1", &[0xff_u8, 0xfe, 0x01, 0x02, 0x03][..])
            .unwrap();
    }
    tx.commit().unwrap();
    assert_eq!(s.board().unwrap(), None);
}
