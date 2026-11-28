//! Daymark redb-backed typed store, index tables and migrations.
//!
//! [`Store`] wraps one redb file. Values are postcard-encoded; the schema
//! version lives in the `meta` table and numbered migrations bring older
//! files forward, copying the file to `<name>.bak-v<old>` first.
#![warn(missing_docs)]

mod briefings;
mod cache;
mod error;
mod meta;
mod migrate;
mod schema;
mod tasks;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use error::StoreError;
pub use meta::{get_meta, set_meta};
pub use tasks::RolloverOutcome;

/// The schema version this build reads and writes.
pub const SCHEMA_VERSION: u32 = 1;

/// A handle to the Daymark database. Cheap to clone; clones share one file.
#[derive(Clone)]
pub struct Store {
    db: Arc<redb::Database>,
    path: PathBuf,
}

impl Store {
    /// Opens the database at `path`, creating and migrating it as needed.
    ///
    /// Returns [`StoreError::Locked`] if the file is already open and
    /// [`StoreError::NewerSchema`] if it was written by a newer build.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        migrate::open_with(path, migrate::MIGRATIONS)
    }

    /// The schema version recorded in the file.
    pub fn schema_version(&self) -> Result<u32, StoreError> {
        migrate::read_version(self.db())
    }

    /// The file this store was opened from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn db(&self) -> &redb::Database {
        &self.db
    }
}
