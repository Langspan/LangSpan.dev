//! Answering a retried request from its stored receipt.

use super::{Execution, Store, StoreResult, retention};
use langspan_core::{Command, Outcome, Route, decide};
use rusqlite::{OptionalExtension, Transaction, params, types::Value};

const SETTLEMENT_COLUMNS: [(&str, &str); 4] = [
    ("prepared_json", "TEXT"),
    ("before_seq", "INTEGER"),
    ("decided_at_ms", "INTEGER"),
    ("event_count", "INTEGER"),
];

pub(super) struct Settlement<'a> {
    pub prepared: &'a Command,
    pub decided_at_ms: u64,
}

pub(super) fn add_settlement_columns(connection: &rusqlite::Connection) -> StoreResult<()> {
    for (column, kind) in SETTLEMENT_COLUMNS {
        let present = connection
            .query_row(
                "SELECT 1 FROM pragma_table_info('receipts') WHERE name = ?1",
                [column],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if !present {
            connection
                .execute_batch(&format!("ALTER TABLE receipts ADD COLUMN {column} {kind}"))?;
        }
    }
    Ok(())
}

pub(super) fn settlement_values(
    settlement: Option<(&Settlement<'_>, i64)>,
    command_json: &str,
    event_count: usize,
) -> StoreResult<[Value; 4]> {
    let unsettled = [Value::Null, Value::Null, Value::Null, Value::Null];
    let Some((settlement, before_seq)) = settlement else {
        return Ok(unsettled);
    };
    let Ok(prepared) = serde_json::to_string(settlement.prepared) else {
        return Ok(unsettled);
    };
    if serde_json::from_str::<Command>(&prepared).ok().as_ref() != Some(settlement.prepared) {
        return Ok(unsettled);
    }
    Ok([
        if prepared == command_json {
            Value::Null
        } else {
            Value::Text(prepared)
        },
        Value::Integer(before_seq),
        Value::Integer(i64::try_from(settlement.decided_at_ms)?),
        Value::Integer(i64::try_from(event_count)?),
    ])
}

pub(super) fn last_seq(transaction: &Transaction<'_>) -> StoreResult<i64> {
    Ok(transaction.query_row(
        "SELECT max(coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'events'), 0),
                    coalesce((SELECT max(seq) FROM events), 0))",
        [],
        |row| row.get(0),
    )?)
}

impl Store {
    pub fn replay(
        &mut self,
        request_id: &str,
        original: &Command,
        now_ms: u64,
    ) -> StoreResult<Option<Execution>> {
        self.refresh(now_ms)?;
        match original.route() {
            Route::Store
                if matches!(
                    original,
                    Command::ConfirmMessageOutput { .. } | Command::RetractMessage { .. }
                ) => {}
            Route::Read | Route::Store | Route::Internal => return Ok(None),
            Route::Decide | Route::Index => {}
        }
        let receipt: Option<(String, String)> = self
            .connection
            .query_row(
                "SELECT command_json, outcome_json FROM receipts WHERE request_id = ?1",
                [request_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((command_json, outcome_json)) = receipt else {
            return Ok(None);
        };
        let unsettled = || {
            Ok(Some(self.execution(
                Outcome::Error {
                    code: "receipt_unreadable".into(),
                    message: "this request ID's earlier outcome was written in a form this build cannot read, and the coordinator's log cannot give it again; the request was already recorded, with any effect it had, so it is not run again. Check its effect in the current state before sending the operation again".into(),
                },
                false,
                now_ms,
            )))
        };
        let Ok(decided) = serde_json::from_str::<Command>(&command_json) else {
            return unsettled();
        };
        // An earlier build may have stored a field the daemon now redacts on
        // receipt (a check's command line), so the identical retry arrives in
        // a form its receipt does not hold. Both sides are compared as the
        // daemon now records them; redaction is a fixed point on its output.
        let mut recorded = decided.clone();
        crate::text::redact::redact_command(&mut recorded);
        let mut retry = original.clone();
        crate::text::redact::redact_command(&mut retry);
        if !recorded.same_request(&retry) {
            return Ok(Some(self.execution(
                Outcome::Error {
                    code: "request_id_conflict".into(),
                    message:
                        "request_id already belongs to a different command; use a new ID".into(),
                },
                false,
                now_ms,
            )));
        }
        let mut outcome = match serde_json::from_str(&outcome_json) {
            Ok(outcome) => outcome,
            Err(_) => match self.settle_from_log(request_id, &decided)? {
                Some(outcome) => outcome,
                None => return unsettled(),
            },
        };
        if let (
            Command::Brief {
                session_id,
                confirm_messages: true,
                ..
            },
            Outcome::Briefing { briefing },
        ) = (original, &mut outcome)
        {
            briefing
                .messages
                .retain(|m| self.pending_output(session_id, m));
            briefing.inflight.retain(|notice| {
                notice
                    .output_key
                    .as_ref()
                    .is_none_or(|key| !self.inflight_output_told(session_id, key))
            });
        }
        if let Outcome::CheckRecorded { check } = &mut outcome {
            crate::text::redact::redact_check(check);
        }
        if let Outcome::Adopted { recorded, .. } = outcome {
            let decision = decide(&self.state, original, request_id, now_ms);
            outcome = match decision.outcome {
                Outcome::Adopted {
                    adoption,
                    root,
                    live,
                    earlier,
                    kept,
                    ..
                } if decision.events.is_empty() => Outcome::Adopted {
                    adoption,
                    root,
                    recorded,
                    live,
                    earlier,
                    kept,
                },
                refused @ Outcome::Error { .. } => refused,
                _ => Outcome::Error {
                    code: "adoption_changed".into(),
                    message: "this adoption's record no longer matches the coordinator's state; run `langspan adopt` again with a new request ID".into(),
                },
            };
        }
        Ok(Some(self.execution(outcome, true, now_ms)))
    }

    fn settle_from_log(&self, request_id: &str, decided: &Command) -> StoreResult<Option<Outcome>> {
        type Row = (Option<String>, Option<i64>, Option<i64>, Option<i64>);
        let row: Row = self.connection.query_row(
            "SELECT prepared_json, before_seq, decided_at_ms, event_count
             FROM receipts WHERE request_id = ?1",
            [request_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        let (prepared, Some(before_seq), Some(decided_at_ms), Some(event_count)) = row else {
            return Ok(None);
        };
        let prepared = match prepared {
            Some(json) => match serde_json::from_str::<Command>(&json) {
                Ok(prepared) => prepared,
                Err(_) => return Ok(None),
            },
            None => decided.clone(),
        };
        let (Ok(before), Ok(decided_at), Ok(count @ 1..)) = (
            u64::try_from(before_seq),
            u64::try_from(decided_at_ms),
            usize::try_from(event_count),
        ) else {
            return Ok(None);
        };
        let Some((mut state, snapshot_seq)) = retention::snapshot_at(&self.connection, before)?
        else {
            return Ok(None);
        };
        retention::replay_after(
            &self.connection,
            &mut state,
            snapshot_seq,
            Some(before),
            |_, _| Ok(()),
        )?;
        let decision = decide(&state, &prepared, request_id, decided_at);
        let mut statement = self
            .connection
            .prepare("SELECT event_json FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2")?;
        let logged = statement
            .query_map(params![before_seq, event_count], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let given = decision
            .events
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()?;
        Ok((given.len() == count && given == logged).then_some(decision.outcome))
    }
}
