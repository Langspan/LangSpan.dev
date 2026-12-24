//! Reads answered from the event log: the dashboard's refusals, the summary
//! of who works now.

use super::{Store, StoreResult};
use langspan_core::{
    Command, DASHBOARD_ITEMS, DENIAL_WINDOW, DenialRecord, Denials, Event, Outcome,
    dashboard_denials,
};
use rusqlite::params;
use std::collections::BTreeSet;

impl Store {
    /// Recent refusals for the dashboard. Conflicts are receipts, not
    /// events, and carry no time; stale-source refusals are the events that
    /// recorded what a refused session was told. Only the newest
    /// `DENIAL_WINDOW` rows of each table are searched, so the cost of a read
    /// does not grow with history.
    pub(super) fn denials(&self, now_ms: u64) -> StoreResult<Denials> {
        let page = i64::try_from(DASHBOARD_ITEMS / 2 + 1)?;
        let window = i64::from(DENIAL_WINDOW);
        let conflicts = self.refused_conflicts(window, page)?;
        let mut statement = self.connection.prepare(
            r#"SELECT event_json FROM events
             WHERE seq > (SELECT coalesce(max(seq), 0) FROM events) - ?1
               AND event_json LIKE '{"type":"source_observed",%'
               AND json_extract(event_json, '$.origin') = 'refused'
             ORDER BY seq DESC LIMIT ?2"#,
        )?;
        let mut rows = statement.query(params![window, page])?;
        let mut refusals = Vec::new();
        while let Some(row) = rows.next()? {
            if let Event::SourceObserved {
                session_id,
                files,
                at_ms,
                generation,
                ..
            } = serde_json::from_str(&row.get::<_, String>(0)?)?
            {
                refusals.push(DenialRecord {
                    session_id,
                    paths: files.into_iter().map(|file| file.path).collect(),
                    holders: Vec::new(),
                    at_ms: Some(at_ms),
                    generation: Some(generation),
                });
            }
        }
        Ok(dashboard_denials(&self.state, now_ms, conflicts, refusals).0)
    }

    pub(super) fn paused(&self, now_ms: u64) -> StoreResult<BTreeSet<String>> {
        let mut conflicts = self.refused_conflicts(i64::from(DENIAL_WINDOW), -1)?;
        for collision in self.collisions()? {
            if collision.kind == langspan_core::CollisionKind::Conflict
                && let Some((requester, holders)) = collision.sessions.split_first()
            {
                conflicts.push(DenialRecord {
                    session_id: requester.clone(),
                    holders: holders.to_vec(),
                    paths: collision.paths,
                    at_ms: None,
                    generation: None,
                });
            }
        }
        Ok(dashboard_denials(&self.state, now_ms, conflicts, Vec::new()).1)
    }

    fn refused_conflicts(&self, window: i64, page: i64) -> StoreResult<Vec<DenialRecord>> {
        let mut statement = self.connection.prepare(
            r#"SELECT command_json, outcome_json, request_id FROM receipts
             WHERE rowid > (SELECT coalesce(max(rowid), 0) FROM receipts) - ?1
               AND outcome_json LIKE '{"type":"conflict"%'
               AND json_extract(outcome_json, '$.type') = 'conflict'
             ORDER BY rowid DESC LIMIT ?2"#,
        )?;
        let mut later = self.connection.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE request_id = ?1
               OR (request_id = ?2
                   AND json_extract(command_json, '$.result') != 'refused_conflict'))",
        )?;
        let mut rows = statement.query(params![window, page])?;
        let mut conflicts = Vec::new();
        while let Some(row) = rows.next()? {
            let first = row.get::<_, String>(2)?;
            let waited: bool = later.query_row(
                params![
                    crate::ids::admission_id(&first),
                    crate::ids::record_id(&first)
                ],
                |found| found.get(0),
            )?;
            if waited {
                continue;
            }
            // A receipt this build cannot read is no denial it can show.
            let (Ok(command), Ok(outcome)) = (
                serde_json::from_str::<Command>(&row.get::<_, String>(0)?),
                serde_json::from_str::<Outcome>(&row.get::<_, String>(1)?),
            ) else {
                continue;
            };
            let (Command::Admit {
                session_id, paths, ..
            }
            | Command::AdmitTool {
                session_id, paths, ..
            }) = command
            else {
                continue;
            };
            let Outcome::Conflict { holders } = outcome else {
                continue;
            };
            let holders: BTreeSet<_> = holders
                .into_iter()
                .map(|holder| holder.session_id)
                .collect();
            conflicts.push(DenialRecord {
                session_id,
                paths,
                holders: holders.into_iter().collect(),
                at_ms: None,
                generation: None,
            });
        }
        Ok(conflicts)
    }

    /// Who works, waits or needs a person now, the refusals since the asked
    /// time, and the last event of the log.
    pub(super) fn state_summary(
        &self,
        root: Option<&str>,
        from_ms: u64,
        now_ms: u64,
    ) -> StoreResult<Outcome> {
        let head: Option<i64> =
            self.connection
                .query_row("SELECT max(seq) FROM events", [], |row| row.get(0))?;
        let paused = self.paused(now_ms)?;
        Ok(Outcome::StateSummary {
            summary: langspan_core::state_summary(&self.state, root, from_ms, &paused, now_ms),
            head_seq: head.map_or(0, |seq| u64::try_from(seq).unwrap_or(0)),
        })
    }
}
