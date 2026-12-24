//! Reads answered from the event log: the summary
//! of who works now.

use super::{Store, StoreResult};
use langspan_core::Outcome;

impl Store {
    pub(super) fn state_summary(
        &self,
        root: Option<&str>,
        from_ms: u64,
        now_ms: u64,
    ) -> StoreResult<Outcome> {
        let head: Option<i64> =
            self.connection
                .query_row("SELECT max(seq) FROM events", [], |row| row.get(0))?;
        Ok(Outcome::StateSummary {
            summary: langspan_core::state_summary(&self.state, root, from_ms, now_ms),
            head_seq: head.map_or(0, |seq| u64::try_from(seq).unwrap_or(0)),
        })
    }
}
