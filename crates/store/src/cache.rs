//! The cached GitHub board snapshot in the `github_cache` table.
//!
//! The cache is disposable: a value that no longer decodes (for example after
//! a core type changed) is a miss, never an error.

use daymark_core::BoardSnapshot;
use redb::{ReadableDatabase, ReadableTable};

use crate::error::StoreError;
use crate::schema::GITHUB_CACHE;
use crate::Store;

/// Cache key of the board snapshot. Bump the suffix if its encoding changes.
const BOARD_KEY: &str = "board.v1";

impl Store {
    /// Caches `b` as the latest board snapshot, replacing the previous one.
    pub fn put_board(&self, b: &BoardSnapshot) -> Result<(), StoreError> {
        let bytes = postcard::to_allocvec(b)?;
        let tx = self.db().begin_write()?;
        {
            let mut table = tx.open_table(GITHUB_CACHE)?;
            table.insert(BOARD_KEY, bytes.as_slice())?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The cached board snapshot. `None` if absent or if the bytes do not
    /// decode (logged as a warning).
    pub fn board(&self) -> Result<Option<BoardSnapshot>, StoreError> {
        let rx = self.db().begin_read()?;
        let table = rx.open_table(GITHUB_CACHE)?;
        let Some(g) = table.get(BOARD_KEY)? else {
            return Ok(None);
        };
        match postcard::from_bytes(g.value()) {
            Ok(b) => Ok(Some(b)),
            Err(e) => {
                tracing::warn!(error = %e, key = BOARD_KEY, "ignoring undecodable github cache entry");
                Ok(None)
            }
        }
    }
}
