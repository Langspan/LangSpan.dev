//! `langspan collisions` (roadmap B19), answered from the event log: the
//! newest refusals and their settlements, read through a partial index, with
//! every generation's clock anchor, derived into items by the core. Nothing
//! is stored for the queue itself, so no item is lost when the daemon is down.

use super::sql::ANCHORS;
use super::{Store, StoreResult, wall_now_ms};
use langspan_core::{CollisionQuery, Event, Outcome, RecordedEvent, collisions};

/// How many of the newest refusal and settlement events one list reads.
const COLLISION_EVENTS: usize = 5000;

/// The events that open and settle a collision: refusals, and landing turns.
macro_rules! collision_kinds {
    () => {
        "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.type') END
         IN ('write_refused', 'refusal_settled', 'turn_taken', 'turn_released')"
    };
}

/// A partial index of those events: an index, not a format change, so a
/// store of any version gains it when opened. It replaces the index of the
/// refusals alone, which a store opened by an earlier version holds.
pub(super) const COLLISION_INDEX: &str = concat!(
    "DROP INDEX IF EXISTS events_collisions;
     CREATE INDEX IF NOT EXISTS events_collision_items ON events(seq) WHERE ",
    collision_kinds!()
);

const COLLISION_NEWEST: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    collision_kinds!(),
    " ORDER BY seq DESC LIMIT ?1"
);

impl Store {
    pub(crate) fn collisions(&self, workspace_id: &str, open_only: bool) -> StoreResult<Outcome> {
        if !self.state.workspaces.contains_key(workspace_id) {
            return Ok(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "no workspace has this ID; `langspan status` lists them".into(),
            });
        }
        let mut statement = self.connection.prepare_cached(COLLISION_NEWEST)?;
        let mut rows = statement.query([i64::try_from(COLLISION_EVENTS)?])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let json: String = row.get(1)?;
            events.push(RecordedEvent {
                seq: u64::try_from(seq)?,
                event: serde_json::from_str(&json)?,
            });
        }
        events.reverse();
        let mut anchors = Vec::new();
        let mut statement = self.connection.prepare_cached(ANCHORS)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            if let Event::ClockAnchored { anchor } = serde_json::from_str(&json)? {
                anchors.push(anchor);
            }
        }
        let mut list = collisions(&CollisionQuery {
            events: &events,
            anchors: &anchors,
            now_ms: wall_now_ms(),
            open_only,
        });
        list.items.retain(|item| item.workspace_id == workspace_id);
        Ok(Outcome::Collisions {
            workspace_id: workspace_id.into(),
            list,
        })
    }
}
