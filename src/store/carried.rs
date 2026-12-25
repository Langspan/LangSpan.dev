use super::{SCHEMA_VERSION, StoreResult, chain, fixture_gate, retention};
use langspan_core::State;
use rusqlite::{Connection, ErrorCode, Transaction, TransactionBehavior};
use std::{path::Path, time::Duration};

const RECEIPTS_ONLY_HOOKS_OF_0_71_0_ASK_FOR: &str = "DELETE FROM receipts WHERE
    CASE WHEN json_valid(command_json) THEN
        json_extract(command_json, '$.op') IN ('interface_shown', 'forget_told')
        OR json_type(command_json, '$.confirm_messages') IS NOT NULL
        OR json_type(command_json, '$.confirm_inflight') IS NOT NULL END
    OR CASE WHEN json_valid(prepared_json) THEN
        json_type(prepared_json, '$.confirm_messages') IS NOT NULL
        OR json_type(prepared_json, '$.confirm_inflight') IS NOT NULL END";

#[derive(Debug)]
pub(crate) struct DoesNotFit {
    pub(crate) format: i64,
    why: String,
}

impl std::fmt::Display for DoesNotFit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a store of format {}: {}", self.format, self.why)
    }
}

impl std::error::Error for DoesNotFit {}

pub(super) fn carry_along(
    connection: &mut Connection,
    path: &Path,
    format: i64,
) -> StoreResult<(State, u64)> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let recovered = work_out_again(&transaction).map_err(|error| {
        let sqlite = error.downcast_ref().map(rusqlite::Error::sqlite_error_code);
        match sqlite.flatten() {
            None | Some(ErrorCode::DatabaseCorrupt | ErrorCode::Unknown) => {
                let why = error.to_string();
                DoesNotFit { format, why }.into()
            }
            Some(_) => error,
        }
    })?;
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    let gate = fixture_gate::configured(path, "LANGSPAN_TEST_CARRY_GATE", "carrying");
    gate.map_or(Ok(()), |gate| {
        fixture_gate::wait(&gate, Duration::from_secs(30))
    })?;
    transaction.commit()?;
    Ok(recovered)
}

fn work_out_again(transaction: &Transaction<'_>) -> StoreResult<(State, u64)> {
    transaction.execute("DELETE FROM snapshots WHERE cutoff_ms = 0", [])?;
    let without_a_snapshot: Option<i64> = transaction.query_row(
        "SELECT max(seq) FROM chain_gaps WHERE seq > (SELECT coalesce(max(seq), 0) FROM snapshots)",
        [],
        |row| row.get(0),
    )?;
    if let Some(seq) = without_a_snapshot {
        return Err(format!("no snapshot holds what the deleted event {seq} gave").into());
    }
    transaction.execute(RECEIPTS_ONLY_HOOKS_OF_0_71_0_ASK_FOR, [])?;
    let (mut state, from) = retention::snapshot(transaction)?;
    let mut replayed = 0;
    let verdict = chain::check(transaction, |seq, json| {
        if seq > from {
            replayed += 1;
            retention::apply_stored(&mut state, seq, json)?;
        }
        Ok(())
    })?;
    match verdict.broken_at {
        Some(seq) => Err(format!("event {seq} does not follow from those before it").into()),
        None => Ok((state, replayed)),
    }
}
