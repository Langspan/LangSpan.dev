//! `langspan usage` (issue #92), answered from the event log: the newest
//! `usage_recorded` events and the generation markers among them, read
//! through a partial index, summed per session and model by the core.

use super::sql::ANCHOR_LOOKUP;
use super::{Store, StoreResult, wall_now_ms};
use langspan_core::{
    Event, Outcome, RecordedEvent, USAGE_EVENTS, UsageQuery, UsageTotals, usage_totals,
};
use rusqlite::OptionalExtension;

/// The recorded turns, and the markers that place them on the wall clock.
macro_rules! usage_kinds {
    () => {
        "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.type') END
         IN ('usage_recorded', 'booted', 'clock_anchored')"
    };
}

/// A partial index of those events. Like the others, an index and not a
/// format change: a store of any version gains it when opened.
pub(super) const USAGE_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_usage ON events(seq) WHERE ",
    usage_kinds!()
);

const USAGE_NEWEST: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    usage_kinds!(),
    " ORDER BY seq DESC LIMIT ?1"
);

impl Store {
    pub(crate) fn usage(
        &self,
        workspace_id: Option<&str>,
        from_ms: Option<u64>,
    ) -> StoreResult<Outcome> {
        if let Some(workspace_id) = workspace_id
            && !self.state.workspaces().contains_key(workspace_id)
        {
            return Ok(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "no workspace has this ID; `langspan status` lists them".into(),
            });
        }
        if from_ms.is_some_and(|from_ms| from_ms > wall_now_ms()) {
            return Ok(Outcome::Error {
                code: "invalid_window".into(),
                message: "the window starts after now; give a --since time in the past".into(),
            });
        }
        Ok(Outcome::Usage {
            usage: self.read_usage(workspace_id, from_ms)?,
        })
    }

    /// The summed turns of a workspace (or all), read from the log.
    pub(super) fn read_usage(
        &self,
        workspace_id: Option<&str>,
        from_ms: Option<u64>,
    ) -> StoreResult<UsageTotals> {
        let mut statement = self.connection.prepare_cached(USAGE_NEWEST)?;
        let mut rows = statement.query([i64::try_from(USAGE_EVENTS)?])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let json: String = row.get(1)?;
            events.push(RecordedEvent {
                seq: u64::try_from(seq)?,
                event: serde_json::from_str(&json)?,
            });
        }
        let older_unread = events.len() == USAGE_EVENTS;
        events.reverse();
        let first = i64::try_from(events.first().map_or(0, |recorded| recorded.seq))?;
        let before: Option<String> = self
            .connection
            .query_row(ANCHOR_LOOKUP, [first], |row| row.get(0))
            .optional()?;
        let anchor = match before
            .map(|json| serde_json::from_str::<Event>(&json))
            .transpose()?
        {
            Some(Event::ClockAnchored { anchor }) => Some(anchor),
            _ => None,
        };
        Ok(usage_totals(&UsageQuery {
            workspace_id,
            from_ms,
            events: &events,
            anchor,
            older_unread,
        }))
    }
}
