use super::{Store, StoreResult};
use langspan_core::{ConflictHistory, ConflictReceipt, Event, Outcome, RecordedEvent};
use rusqlite::{Connection, OptionalExtension};
use std::collections::BTreeSet;

const CONFLICT: &str = "CASE WHEN json_valid(outcome_json) THEN json_extract(outcome_json, '$.type') END IN ('conflict','semantic_conflict')";

pub(super) fn index(connection: &Connection) -> StoreResult<()> {
    connection.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS receipts_conflict_seq ON receipts(before_seq) WHERE {CONFLICT}"
    ))?;
    Ok(())
}

impl Store {
    pub(super) fn conflict_receipts(
        &self,
        events: &[RecordedEvent],
    ) -> StoreResult<ConflictHistory> {
        let mut history = ConflictHistory::default();
        let (Some(first), Some(last)) = (events.first(), events.last()) else {
            return Ok(history);
        };
        let mut rows = self.connection.prepare_cached(&format!(
            "SELECT request_id, before_seq, decided_at_ms, event_count,
                    CASE WHEN json_valid(coalesce(prepared_json, command_json))
                         THEN json_extract(coalesce(prepared_json, command_json), '$.session_id') END, outcome_json
             FROM receipts WHERE {CONFLICT} AND before_seq BETWEEN ?1 AND ?2
             ORDER BY before_seq, rowid"
        ))?;
        let mut wait = self.connection.prepare_cached(
            "SELECT before_seq, event_count FROM receipts WHERE request_id = ?1
             AND CASE WHEN json_valid(command_json) THEN json_extract(command_json, '$.op') END = 'record_wait'
             AND before_seq IS NOT NULL AND event_count IS NOT NULL",
        )?;
        let mut rows = rows.query([i64::try_from(first.seq)?, i64::try_from(last.seq)?])?;
        while let Some(row) = rows.next()? {
            let (Some(waiter), Some(at_ms), Ok(outcome)) = (
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<i64>>(2)?,
                serde_json::from_str(&row.get::<_, String>(5)?),
            ) else {
                continue;
            };
            let at_ms = u64::try_from(at_ms)?;
            let after_seq = u64::try_from(row.get::<_, i64>(1)?)?;
            let count = u64::try_from(row.get::<_, i64>(3)?)?;
            history
                .reported
                .extend(after_seq + 1..=(after_seq + count).min(last.seq));
            let id: String = row.get(0)?;
            if let Some((before, count)) = wait
                .query_row([crate::ids::record_id(&id)], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                })
                .optional()?
            {
                let (before, count) = (u64::try_from(before)?, u64::try_from(count)?);
                history
                    .reported
                    .extend(before + 1..=(before + count).min(last.seq));
            }
            history.receipts.push(ConflictReceipt {
                after_seq,
                at_ms,
                waiter,
                outcome,
            });
        }
        let modules: BTreeSet<_> = history
            .receipts
            .iter()
            .filter_map(|r| match &r.outcome {
                Outcome::SemanticConflict {
                    holder_session_id,
                    holder_scope,
                    ..
                } => Some((holder_session_id, holder_scope)),
                _ => None,
            })
            .collect();
        if !modules.is_empty() {
            let mut grant = self.connection.prepare_cached(
                "SELECT coalesce(prepared_json, command_json) FROM receipts WHERE request_id = ?1",
            )?;
            for record in events {
                if let Event::LeaseGranted { lease } = &record.event
                    && lease
                        .paths
                        .iter()
                        .any(|path| modules.contains(&(&lease.session_id, path)))
                    && let Some(json) = grant
                        .query_row([&lease.lease_id], |row| row.get::<_, String>(0))
                        .optional()?
                    && let Ok(cmd) = serde_json::from_str(&json)
                {
                    history.symbol_grants.insert(lease.lease_id.clone(), cmd);
                }
            }
        }
        Ok(history)
    }
}
