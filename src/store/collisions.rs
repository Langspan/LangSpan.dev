//! `langspan collisions` (roadmap B19), answered from the event log: the
//! newest refusals and their settlements, read through a partial index, with
//! every generation's clock anchor, derived into items by the core. Nothing
//! is stored for the queue itself, so no item is lost when the daemon is down.

use super::sql::ANCHORS;
use super::{Store, StoreResult, wall_now_ms};
use langspan_core::{
    CollisionList, CollisionQuery, CollisionState, Event, Outcome, RecordedEvent, collisions,
};

/// How many of the newest refusal and settlement events one list reads.
const COLLISION_EVENTS: usize = 5000;

/// The events that open and settle a collision: refusals, landing turns and
/// a hand resolution.
macro_rules! collision_kinds {
    () => {
        "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.type') END
         IN ('write_refused', 'refusal_settled', 'turn_taken', 'turn_released', 'collision_resolved')"
    };
}

/// A partial index of those events: an index, not a format change, so a
/// store of any version gains it when opened. It replaces the index of the
/// refusals alone, which a store opened by an earlier version holds.
pub(super) const COLLISION_INDEX: &str = concat!(
    "DROP INDEX IF EXISTS events_collisions;
     DROP INDEX IF EXISTS events_collision_items;
     CREATE INDEX IF NOT EXISTS events_collision_log ON events(seq) WHERE ",
    collision_kinds!()
);

const COLLISION_NEWEST: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    collision_kinds!(),
    " ORDER BY seq DESC LIMIT ?1"
);

impl Store {
    pub(crate) fn collisions(&self, workspace_id: &str, open_only: bool) -> StoreResult<Outcome> {
        Ok(match self.collision_list(workspace_id, open_only)? {
            Ok(list) => Outcome::Collisions {
                workspace_id: workspace_id.into(),
                list,
            },
            Err(refusal) => refusal,
        })
    }

    /// Mark the open collision `collision_id` resolved by `session_id` (none
    /// for the owner's terminal). One already closed is answered as it is and
    /// nothing is recorded, so a retry appends nothing.
    pub(crate) fn collision_resolve(
        &mut self,
        workspace_id: &str,
        collision_id: &str,
        session_id: Option<&str>,
    ) -> StoreResult<Outcome> {
        let list = match self.collision_list(workspace_id, false)? {
            Ok(list) => list,
            Err(refusal) => return Ok(refusal),
        };
        let Some(mut collision) = list.items.into_iter().find(|item| item.id == collision_id)
        else {
            return Ok(Outcome::Error {
                code: "unknown_collision".into(),
                message: format!(
                    "workspace has no collision {collision_id}; `langspan collisions {workspace_id}` lists them"
                ),
            });
        };
        if collision.state == CollisionState::Open {
            self.commit(
                &[Event::CollisionResolved {
                    workspace_id: workspace_id.into(),
                    collision_id: collision_id.into(),
                    session_id: session_id.map(Into::into),
                }],
                None,
            )?;
            collision.state = CollisionState::Resolved;
            collision.resolved_by = session_id.map(Into::into);
        }
        Ok(Outcome::CollisionResolved { collision })
    }

    /// The workspace's list, or the refusal for an unknown workspace.
    pub(super) fn collision_list(
        &self,
        workspace_id: &str,
        open_only: bool,
    ) -> StoreResult<Result<CollisionList, Outcome>> {
        if !self.state.workspaces.contains_key(workspace_id) {
            return Ok(Err(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "no workspace has this ID; `langspan status` lists them".into(),
            }));
        }
        let mut list = self.all_collisions(open_only)?;
        list.items.retain(|item| item.workspace_id == workspace_id);
        Ok(Ok(list))
    }

    /// The items of every workspace, from the newest events of the log.
    pub(super) fn all_collisions(&self, open_only: bool) -> StoreResult<CollisionList> {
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
        Ok(collisions(&CollisionQuery {
            events: &events,
            anchors: &anchors,
            now_ms: wall_now_ms(),
            open_only,
        }))
    }
}
