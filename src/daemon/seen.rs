use crate::store::{Execution, Store};
use langspan_core::{Command, ErrorCode, Outcome};

pub(super) fn record(store: &mut Store, session_id: String, outcome: &Outcome, now: u64) {
    if matches!(
        outcome,
        Outcome::Error { code, .. } if code == ErrorCode::SessionEnded.as_str()
    ) {
        return;
    }
    if !langspan_core::session_seen_due(store.state(), &session_id, now) {
        return;
    }
    let id = super::internal_request_id("seen", store.state().generation(), now);
    let command = Command::SessionSeen { session_id };
    let failure = match store.execute(&id, &command, &command, now) {
        Ok(Execution {
            outcome: Outcome::Error { code, message },
            ..
        }) => Some(format!("{code}: {message}")),
        Ok(_) => None,
        Err(error) => Some(error.to_string()),
    };
    if let Some(detail) = failure {
        crate::text::log_line::log_json(
            &serde_json::json!({"level":"warn","event":"session_seen_failed","detail":detail}),
        );
    }
}
