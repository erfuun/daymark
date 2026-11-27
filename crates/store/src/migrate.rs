//! Numbered schema migrations and the open path that runs them.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use redb::{Database, ReadableDatabase, WriteTransaction};

use crate::error::StoreError;
use crate::meta::{get_meta, set_meta, SCHEMA_VERSION_KEY};
use crate::schema::{BRIEFINGS, GITHUB_CACHE, META, TASKS, TASKS_BY_DAY};
use crate::Store;

/// One schema step. `MIGRATIONS[i]` takes version `i` to `i + 1`; the runner
/// records the new version in the same transaction.
pub type Migration = fn(&WriteTransaction) -> Result<(), StoreError>;

/// Version 0 (empty file) to version 1: create every table.
fn m0_create_v1_tables(tx: &WriteTransaction) -> Result<(), StoreError> {
    tx.open_table(TASKS)?;
    tx.open_table(TASKS_BY_DAY)?;
    tx.open_table(BRIEFINGS)?;
    tx.open_table(GITHUB_CACHE)?;
    tx.open_table(META)?;
    Ok(())
}

/// All migrations, oldest first. Its length is the current schema version.
pub(crate) static MIGRATIONS: &[Migration] = &[m0_create_v1_tables];

pub(crate) fn read_version(db: &Database) -> Result<u32, StoreError> {
    let rx = db.begin_read()?;
    Ok(get_meta::<u32>(&rx, SCHEMA_VERSION_KEY)?.unwrap_or(0))
}

fn backup_path(path: &Path, version: u32) -> PathBuf {
    let mut name: OsString = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".bak-v{version}"));
    path.with_file_name(name)
}

/// Opens (creating if needed) the database at `path` and brings it to the
/// version `migrations.len()`.
///
/// A file at an older non-zero version is copied to `<file>.bak-v<old>`
/// before any migration runs. A file at a newer version is refused untouched.
pub(crate) fn open_with(path: &Path, migrations: &[Migration]) -> Result<Store, StoreError> {
    let target = migrations.len() as u32;
    let mut db = Database::create(path)?;
    let found = read_version(&db)?;
    if found > target {
        return Err(StoreError::NewerSchema {
            found,
            supported: target,
        });
    }
    if found > 0 && found < target {
        // redb holds an exclusive lock, so close the handle, copy, reopen.
        drop(db);
        fs::copy(path, backup_path(path, found))?;
        db = Database::create(path)?;
    }
    for (i, migrate) in migrations.iter().enumerate().skip(found as usize) {
        let tx = db.begin_write()?;
        migrate(&tx)?;
        set_meta(&tx, SCHEMA_VERSION_KEY, &(i as u32 + 1))?;
        tx.commit()?;
    }
    Ok(Store {
        db: Arc::new(db),
        path: path.to_path_buf(),
    })
}
