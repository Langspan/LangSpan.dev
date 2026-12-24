//! Reads answered from the event log: the summary
//! of who works now and a workspace's changes.

use super::{Store, StoreResult};
use langspan_core::{Outcome, RecordedEvent};
use rusqlite::{OptionalExtension, params};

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

    pub(super) fn changes(
        &self,
        workspace_id: &str,
        after: u64,
        limit: u32,
    ) -> StoreResult<Outcome> {
        if !self.state.workspaces().contains_key(workspace_id) {
            return Ok(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "register this workspace before reading its changes".into(),
            });
        }
        if !(1..=1000).contains(&limit) {
            return Ok(Outcome::Error {
                code: "invalid_limit".into(),
                message: "change limit must be between 1 and 1000".into(),
            });
        }
        let summary: Option<String> = self
            .connection
            .query_row(
                "SELECT summary_json FROM git_snapshots WHERE workspace_id=?1",
                [workspace_id],
                |row| row.get(0),
            )
            .optional()?;
        let scan = summary
            .map(|json| self.rescans.get(workspace_id).cloned().unwrap_or(json))
            .map(|json| serde_json::from_str(&json))
            .transpose()?;
        let mut statement = self.connection.prepare(
            "SELECT seq,event_json FROM events
             WHERE json_extract(event_json,'$.type') IN ('disk_observed','branch_observed')
               AND (CASE WHEN json_valid(event_json) THEN json_extract(event_json,'$.observation.workspace_id') END)=?1 AND seq>?2
             ORDER BY seq LIMIT ?3"
        )?;
        let mut rows = statement.query(params![
            workspace_id,
            i64::try_from(after).unwrap_or(i64::MAX),
            i64::from(limit)
        ])?;
        let mut events = Vec::new();
        let mut bytes = 0;
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let json: String = row.get(1)?;
            if bytes + json.len() + 64 > 48 * 1024 {
                if events.is_empty() {
                    return Err("one observation exceeds the transport page budget".into());
                }
                break;
            }
            bytes += json.len() + 64;
            events.push(RecordedEvent {
                seq: u64::try_from(seq)?,
                event: serde_json::from_str(&json)?,
            });
        }
        Ok(Outcome::Changes { events, scan })
    }
}
