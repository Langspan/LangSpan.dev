use super::{StoreResult, chain, retention};
use langspan_core::State;
use std::path::Path;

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
