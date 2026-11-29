//! Which sessions are in a reply (issue #714): from a prompt to the stop
//! that ends the reply, or the session's end. A session whose last tool
//! call is a long command, or a wait on a subagent, sends nothing while it
//! runs, and is still working.

use crate::{BRIEF_HORIZON_MS, Event, State};

/// How long after its last step a session in a reply still counts as
/// working. One that ended without a stop is idle once this has passed.
const HORIZON_MS: u64 = 2 * 60 * 60 * 1000;

/// Whether `session`, last seen `age_ms` ago in this run, counts as
/// working: within the briefing horizon, or within `HORIZON_MS` while in
/// a reply.
pub(crate) fn working(state: &State, session: &str, age_ms: u64) -> bool {
    age_ms <= BRIEF_HORIZON_MS || (state.replying.contains_key(session) && age_ms <= HORIZON_MS)
}

/// Notes a prompt, a stop, an end or a restart; `apply` calls it once it
/// has accepted the event.
pub(crate) fn apply(state: &mut State, event: &Event) {
    match event {
        Event::SessionPrompted {
            session_id, at_ms, ..
        } => {
            state.replying.insert(session_id.clone(), *at_ms);
        }
        Event::SessionStopped { session_id, .. } | Event::SessionEnded { session_id } => {
            state.replying.remove(session_id);
        }
        // A reply's times belong to the run that recorded them.
        Event::Booted { .. } => state.replying.clear(),
        _ => {}
    }
}
