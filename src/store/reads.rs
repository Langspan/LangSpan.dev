//! Reads answered from the event log: the summary
//! of who works now, a definition's history and a workspace's changes.

use super::fit::fits;
use super::sql::{
    ANCHORS, FORGETTING_LOOKUP, HISTORY_BEFORE, HISTORY_FOLLOWING, MOVES_LOOKUP, RETRACTION_LOOKUP,
};
use super::{HISTORY_BUDGET_BYTES, Store, StoreResult};
use langspan_core::{
    Event, HISTORY_EVENTS, HISTORY_MOVES, HistoryQuery, Outcome, RecordedEvent, definition_history,
};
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

    /// A definition's history (roadmap D4): the newest `HISTORY_EVENTS`
    /// events of the kinds it reads before `before_seq`, the notes and
    /// messages after that point, and every generation's anchor, decided by
    /// the core. Reads only, through the `events_history` index, the
    /// forgettings of the notes read through `events_forgotten` and the
    /// withdrawals of the messages read through `events_retracted`, by note
    /// or message and not within a capped window; it writes nothing and
    /// delivers nothing.
    /// When the log holds older events than those read, the answer says
    /// `truncated` with a `next_seq` that reads on from there.
    pub fn history(
        &self,
        (workspace_id, name, path): (&str, &str, Option<&str>),
        limit: u32,
        before_seq: Option<u64>,
        now_ms: u64,
    ) -> StoreResult<Outcome> {
        let rows_of = |mut rows: rusqlite::Rows<'_>| -> StoreResult<Vec<RecordedEvent>> {
            let mut events = Vec::new();
            while let Some(row) = rows.next()? {
                let seq: i64 = row.get(0)?;
                let json: String = row.get(1)?;
                events.push(RecordedEvent {
                    seq: u64::try_from(seq)?,
                    event: serde_json::from_str(&json)?,
                });
            }
            Ok(events)
        };
        let read = |sql: &str, from: i64, count: usize| -> StoreResult<Vec<RecordedEvent>> {
            let mut statement = self.connection.prepare_cached(sql)?;
            rows_of(statement.query(params![from, i64::try_from(count)?])?)
        };
        let before = before_seq.map_or(i64::MAX, |seq| i64::try_from(seq).unwrap_or(i64::MAX));
        let mut events = read(HISTORY_BEFORE, before, HISTORY_EVENTS)?;
        let older = (events.len() == HISTORY_EVENTS)
            .then(|| events.last().map(|recorded| recorded.seq))
            .flatten();
        if before_seq.is_some() {
            events.extend(read(HISTORY_FOLLOWING, before, HISTORY_EVENTS)?);
        }
        let read_seqs: std::collections::BTreeSet<u64> =
            events.iter().map(|recorded| recorded.seq).collect();
        let notes: std::collections::BTreeSet<String> = events
            .iter()
            .filter_map(|recorded| match &recorded.event {
                Event::Remembered { note, .. } if note.workspace_id == workspace_id => {
                    Some(note.note_id.clone())
                }
                _ => None,
            })
            .collect();
        let mut statement = self.connection.prepare_cached(FORGETTING_LOOKUP)?;
        for note_id in &notes {
            let forgettings = rows_of(statement.query([note_id])?)?;
            events.extend(
                forgettings
                    .into_iter()
                    .filter(|recorded| !read_seqs.contains(&recorded.seq)),
            );
        }
        drop(statement);
        let messages: std::collections::BTreeSet<String> = events
            .iter()
            .filter_map(|recorded| match &recorded.event {
                Event::MessageSent { message, .. } if message.workspace_id == workspace_id => {
                    Some(message.message_id.clone())
                }
                _ => None,
            })
            .collect();
        let mut statement = self.connection.prepare_cached(RETRACTION_LOOKUP)?;
        for message_id in &messages {
            events.extend(rows_of(statement.query([message_id])?)?);
        }
        drop(statement);
        let mut statement = self.connection.prepare_cached(MOVES_LOOKUP)?;
        let moves = rows_of(statement.query([i64::try_from(HISTORY_MOVES)?])?)?;
        drop(statement);
        let mut anchors = Vec::new();
        let mut statement = self.connection.prepare_cached(ANCHORS)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            if let Event::ClockAnchored { anchor } = serde_json::from_str(&json)? {
                anchors.push(anchor);
            }
        }
        let query = HistoryQuery {
            workspace_id,
            name,
            path,
            limit,
            before_seq,
            events: &events,
            moves: &moves,
            anchors: &anchors,
            now_ms,
        };
        let mut history = match definition_history(&self.state, &query) {
            Ok(history) => history,
            Err(failure) => {
                return Ok(Outcome::Error {
                    code: failure.code,
                    message: failure.message,
                });
            }
        };
        if let (Some(oldest), false) = (older, history.truncated) {
            history.truncated = true;
            history.next_seq = Some(oldest);
        }
        history.shrink_until(|history| fits(history, HISTORY_BUDGET_BYTES));
        Ok(Outcome::History { history })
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
