//! Typed access to the `meta` table.

use redb::{ReadTransaction, ReadableTable, TableError, WriteTransaction};
use serde::{de::DeserializeOwned, Serialize};

use crate::error::StoreError;
use crate::schema::META;

/// Meta key holding the schema version as a postcard `u32`.
pub const SCHEMA_VERSION_KEY: &str = "schema_version";

/// Reads and decodes a meta value. `None` if the key or the table is absent.
pub fn get_meta<T: DeserializeOwned>(
    tx: &ReadTransaction,
    key: &str,
) -> Result<Option<T>, StoreError> {
    let table = match tx.open_table(META) {
        Ok(t) => t,
        Err(TableError::TableDoesNotExist(_)) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let Some(guard) = table.get(key)? else {
        return Ok(None);
    };
    Ok(Some(postcard::from_bytes(guard.value())?))
}

/// Encodes and writes a meta value inside `tx`.
pub fn set_meta<T: Serialize>(
    tx: &WriteTransaction,
    key: &str,
    value: &T,
) -> Result<(), StoreError> {
    let bytes = postcard::to_allocvec(value)?;
    let mut table = tx.open_table(META)?;
    table.insert(key, bytes.as_slice())?;
    Ok(())
}
