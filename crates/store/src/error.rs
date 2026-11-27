//! The store's error type.

/// Everything that can go wrong opening or using the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Another handle (this process or another) already has the file open.
    #[error("the database is already open in another Daymark instance")]
    Locked,
    /// The file was written by a newer Daymark than this one.
    #[error("database schema v{found} is newer than the v{supported} this build supports")]
    NewerSchema {
        /// Version recorded in the file.
        found: u32,
        /// Highest version this build understands.
        supported: u32,
    },
    /// The file is damaged or not a Daymark database.
    #[error("database is corrupt: {0}")]
    Corrupt(String),
    /// A filesystem error (backup copy, create).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// A value failed to encode or decode.
    #[error("codec error: {0}")]
    Codec(String),
    /// Any other redb failure.
    #[error("database error: {0}")]
    Db(String),
}

impl From<redb::DatabaseError> for StoreError {
    fn from(e: redb::DatabaseError) -> Self {
        match e {
            redb::DatabaseError::DatabaseAlreadyOpen => StoreError::Locked,
            redb::DatabaseError::Storage(s) => s.into(),
            other => StoreError::Db(other.to_string()),
        }
    }
}

impl From<redb::StorageError> for StoreError {
    fn from(e: redb::StorageError) -> Self {
        match e {
            redb::StorageError::Corrupted(m) => StoreError::Corrupt(m),
            redb::StorageError::Io(io) => StoreError::Io(io),
            other => StoreError::Db(other.to_string()),
        }
    }
}

impl From<redb::TransactionError> for StoreError {
    fn from(e: redb::TransactionError) -> Self {
        match e {
            redb::TransactionError::Storage(s) => s.into(),
            other => StoreError::Db(other.to_string()),
        }
    }
}

impl From<redb::TableError> for StoreError {
    fn from(e: redb::TableError) -> Self {
        match e {
            redb::TableError::Storage(s) => s.into(),
            other => StoreError::Db(other.to_string()),
        }
    }
}

impl From<redb::CommitError> for StoreError {
    fn from(e: redb::CommitError) -> Self {
        match e {
            redb::CommitError::Storage(s) => s.into(),
            other => StoreError::Db(other.to_string()),
        }
    }
}

impl From<postcard::Error> for StoreError {
    fn from(e: postcard::Error) -> Self {
        StoreError::Codec(e.to_string())
    }
}
