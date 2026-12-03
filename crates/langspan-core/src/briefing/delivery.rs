//! Events for the items in a delivering briefing.
use crate::*;

pub(super) fn record_items(
    events: &mut Vec<Event>,
    briefing: &Briefing,
    command: &Command,
    now_ms: u64,
    generation: u64,
) {
    let session_id = &briefing.session_id;
    events.extend(crate::messages::briefing_message_events(
        &briefing.messages,
        session_id,
        command,
        now_ms,
        generation,
    ));
    events.extend(crate::remote::delivered(briefing));
    events.extend(
        briefing
            .retracted
            .iter()
            .map(|retracted| Event::RetractionDelivered {
                session_id: session_id.clone(),
                message_id: retracted.message_id.clone(),
            }),
    );
    events.extend(briefing.trail.iter().map(|view| Event::TrailTaken {
        workspace_id: view.trail.workspace_id.clone(),
        from: view.trail.session_id.clone(),
        session_id: session_id.clone(),
    }));
    events.extend(briefing.checks.iter().map(|notice| Event::CheckDelivered {
        session_id: session_id.clone(),
        check_id: notice.check_id.clone(),
    }));
}
