//! `langspan git-trouble`'s live counts (issue #83), answered from the event
//! log: the newest `git_trouble_observed` events and the generation markers
//! among them, read through a partial index, counted by the core.

use super::{Store, StoreResult};
use langspan_core::{Event, GIT_TROUBLE_EVENTS, Outcome, WorkspaceId, live_trouble};

/// The recorded trouble, and the markers that place it on the wall clock.
macro_rules! trouble_kinds {
    () => {
        "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.type') END
         IN ('git_trouble_observed', 'booted', 'clock_anchored')"
    };
}

/// A partial index of those events: an index, not a format change, so a
/// store of any version gains it when opened.
pub(super) const GIT_TROUBLE_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_git_trouble ON events(seq) WHERE ",
    trouble_kinds!()
);

const TROUBLE_NEWEST: &str = concat!(
    "SELECT event_json FROM events WHERE ",
    trouble_kinds!(),
    " ORDER BY seq DESC LIMIT ?1"
);

impl Store {
    pub(crate) fn git_trouble(&self, workspace_id: &str) -> StoreResult<Outcome> {
        if !self.state.workspaces().contains_key(workspace_id) {
            return Ok(Outcome::Error {
                code: "unknown_workspace".into(),
                message: "no workspace has this ID; `langspan status` lists them".into(),
            });
        }
        let mut statement = self.connection.prepare_cached(TROUBLE_NEWEST)?;
        // The markers come with the trouble, so a few more rows than the
        // trouble events it counts.
        let mut rows = statement.query([i64::try_from(GIT_TROUBLE_EVENTS.saturating_mul(2))?])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            events.push(serde_json::from_str::<Event>(&json)?);
        }
        let read = events
            .iter()
            .filter(|event| matches!(event, Event::GitTroubleObserved { .. }))
            .count();
        events.reverse();
        let mut live = live_trouble(&events, &WorkspaceId::from(workspace_id));
        live.older_unread = read >= GIT_TROUBLE_EVENTS;
        Ok(Outcome::GitTrouble { live })
    }
}
