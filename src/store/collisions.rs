//! `langspan collisions` (roadmap B19): derived from the event log's newest
//! refusal and settlement events plus generation clock anchors.

use super::sql::ANCHORS;
use super::{Store, StoreResult, wall_now_ms};
use langspan_core::{
    CollisionList, CollisionQuery, CollisionState, Event, Outcome, RecordedEvent, collisions,
};

const COLLISION_EVENTS: usize = 5000;

macro_rules! collision_kinds {
    () => {
        "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.type') END
         IN ('write_refused', 'refusal_settled', 'turn_taken', 'turn_released', 'collision_resolved')"
    };
}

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

    /// Resolves `collision_id` if still open; closed items return unchanged.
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

    pub(super) fn collision_list(
        &self,
        workspace_id: &str,
        open_only: bool,
    ) -> StoreResult<Result<CollisionList, Outcome>> {
        if !self.state.workspaces().contains_key(workspace_id) {
            return Ok(Err(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "no workspace has this ID; `langspan status` lists them".into(),
            }));
        }
        let mut list = self.all_collisions(open_only)?;
        list.items.retain(|item| item.workspace_id == workspace_id);
        Ok(Ok(list))
    }

    pub(super) fn all_collisions(&self, open_only: bool) -> StoreResult<CollisionList> {
        let mut stmt = self.connection.prepare_cached(COLLISION_NEWEST)?;
        let mut rows = stmt.query([i64::try_from(COLLISION_EVENTS)?])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            events.push(RecordedEvent {
                seq: u64::try_from(row.get::<_, i64>(0)?)?,
                event: serde_json::from_str(&row.get::<_, String>(1)?)?,
            });
        }
        events.reverse();
        let mut stmt = self.connection.prepare_cached(ANCHORS)?;
        let mut rows = stmt.query([])?;
        let mut anchors = Vec::new();
        while let Some(row) = rows.next()? {
            if let Event::ClockAnchored { anchor } =
                serde_json::from_str(&row.get::<_, String>(0)?)?
            {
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
