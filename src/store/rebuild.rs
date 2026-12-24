//! The coordinator's state at a past event, rebuilt from the log alone
//! (roadmap J9, issue #91; ADR 0043, "Determinism and replay"): the newest
//! snapshot at or below that sequence, then each event after it up to that
//! sequence, folded as the coordinator folds them when it starts. Nothing is
//! written.

use super::{StoreResult, chain, retention};
use langspan_core::State;
use std::path::Path;

/// The state the coordinator held when its log ended at `at`, or at the
/// log's head when `at` is `None`, and that sequence. The store is opened
/// read-only and read in one transaction, so a running coordinator's later
/// writes are not seen halfway.
pub fn state_at(path: &Path, at: Option<u64>) -> StoreResult<(u64, State)> {
    chain::read_only(path, |connection| {
        let read = connection.unchecked_transaction()?;
        super::check_existing_store(&read, path)?;
        let compacted = retention::compacted_seq(&read)?;
        let head: Option<i64> =
            read.query_row("SELECT max(seq) FROM events", [], |row| row.get(0))?;
        let head = head.map_or(Ok(0), u64::try_from)?.max(compacted);
        let at = at.unwrap_or(head);
        if at > head {
            return Err(
                format!("the event log ends at event {head}; ask for --at {head} or less").into(),
            );
        }
        let Some((mut state, from)) = retention::snapshot_at(&read, at)? else {
            return Err(format!(
                "the events up to {compacted} were removed by compaction; replay can rebuild event {compacted} and later"
            )
            .into());
        };
        retention::replay_after(&read, &mut state, from, Some(at), |_, _| Ok(()))?;
        Ok((at, state))
    })
}
