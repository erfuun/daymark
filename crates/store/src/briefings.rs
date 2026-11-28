//! Stored briefings (one per app day), the "last briefing built" marker and the day whose
//! briefing the user has seen.
//!
//! The `briefings` table is keyed by the ISO date text `YYYY-MM-DD`, which
//! sorts the same as the dates themselves, so a reverse scan is newest first.

use daymark_core::Briefing;
use jiff::civil::Date;
use jiff::Timestamp;
use redb::{ReadableDatabase, ReadableTable};

use crate::error::StoreError;
use crate::meta::{get_meta, set_meta};
use crate::schema::BRIEFINGS;
use crate::Store;

/// Meta key holding when the last briefing was shown, a postcard `Timestamp`.
const LAST_BRIEFING_KEY: &str = "last_briefing_at";
/// Meta key holding the app day whose briefing was last shown to the user, a postcard `Date`.
/// Absent until the first one is shown; no schema change (meta values are per key).
const BRIEFING_SEEN_KEY: &str = "briefing_seen";

fn key(day: Date) -> String {
    day.to_string()
}

impl Store {
    /// Stores the briefing for `b.day`, replacing any earlier one.
    pub fn put_briefing(&self, b: &Briefing) -> Result<(), StoreError> {
        let bytes = postcard::to_allocvec(b)?;
        let tx = self.db().begin_write()?;
        {
            let mut table = tx.open_table(BRIEFINGS)?;
            table.insert(key(b.day).as_str(), bytes.as_slice())?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The briefing stored for `day`, if any.
    pub fn briefing(&self, day: Date) -> Result<Option<Briefing>, StoreError> {
        let rx = self.db().begin_read()?;
        let table = rx.open_table(BRIEFINGS)?;
        let k = key(day);
        let Some(g) = table.get(k.as_str())? else {
            return Ok(None);
        };
        Ok(Some(postcard::from_bytes(g.value())?))
    }

    /// Days that have a stored briefing, newest first.
    pub fn briefing_days(&self) -> Result<Vec<Date>, StoreError> {
        let rx = self.db().begin_read()?;
        let table = rx.open_table(BRIEFINGS)?;
        let mut out = Vec::new();
        for entry in table.iter()?.rev() {
            let (k, _) = entry?;
            let day = k
                .value()
                .parse::<Date>()
                .map_err(|e| StoreError::Corrupt(format!("bad briefing key: {e}")))?;
            out.push(day);
        }
        Ok(out)
    }

    /// When a briefing was last shown, if ever.
    pub fn last_briefing_at(&self) -> Result<Option<Timestamp>, StoreError> {
        get_meta(&self.db().begin_read()?, LAST_BRIEFING_KEY)
    }

    /// Records when a briefing was last shown.
    pub fn set_last_briefing_at(&self, t: Timestamp) -> Result<(), StoreError> {
        let tx = self.db().begin_write()?;
        set_meta(&tx, LAST_BRIEFING_KEY, &t)?;
        tx.commit()?;
        Ok(())
    }

    /// The app day whose briefing the user last saw, if any.
    pub fn briefing_seen(&self) -> Result<Option<Date>, StoreError> {
        get_meta(&self.db().begin_read()?, BRIEFING_SEEN_KEY)
    }

    /// Records that the user has seen the briefing for `day`.
    pub fn set_briefing_seen(&self, day: Date) -> Result<(), StoreError> {
        let tx = self.db().begin_write()?;
        set_meta(&tx, BRIEFING_SEEN_KEY, &day)?;
        tx.commit()?;
        Ok(())
    }
}
