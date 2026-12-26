use crate::{BRIEF_HORIZON_MS, Event, State};

const HORIZON_MS: u64 = 2 * 60 * 60 * 1000;

pub(crate) fn working(state: &State, session: &str, age_ms: u64) -> bool {
    age_ms <= BRIEF_HORIZON_MS || (state.replying.contains_key(session) && age_ms <= HORIZON_MS)
}

pub(crate) fn apply(state: &mut State, event: &Event) {
    match event {
        Event::SessionPrompted {
            session_id, at_ms, ..
        } => {
            state.replying.insert(session_id.clone(), *at_ms);
        }
        Event::SessionStopped { session_id, .. } | Event::SessionEnded { session_id, .. } => {
            state.replying.remove(session_id);
        }
        Event::Booted { .. } => state.replying.clear(),
        _ => {}
    }
}
