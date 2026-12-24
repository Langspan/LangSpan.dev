//! The open collisions (roadmap B19), derived from the event log's newest
//! refusal and settlement events plus generation clock anchors.

use super::sql::ANCHORS;
use super::{Store, StoreResult, wall_now_ms};
use langspan_core::{Collision, CollisionQuery, Event, RecordedEvent, collisions};

const COLLISION_EVENTS: usize = 5000;

macro_rules! collision_kinds {
    () => {
        "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.type') END
         IN ('write_refused', 'refusal_settled', 'turn_taken', 'turn_released')"
    };
}

pub(super) const COLLISION_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_collision_log ON events(seq) WHERE ",
    collision_kinds!()
);

const COLLISION_NEWEST: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    collision_kinds!(),
    " ORDER BY seq DESC LIMIT ?1"
);

impl Store {
    pub(super) fn collisions(&self) -> StoreResult<Vec<Collision>> {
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
        }))
    }
}
