//! Partial indexes and matching lookups: each predicate is defined once so
//! SQLite matches the index and query ASTs identically.

macro_rules! json_field {
    ($path:literal) => {
        concat!(
            "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '",
            $path,
            "') END"
        )
    };
}

macro_rules! event_type {
    ($cond:literal) => {
        concat!(json_field!("$.type"), " ", $cond)
    };
}

macro_rules! pred {
    (marker) => {
        event_type!("IN ('booted', 'clock_anchored')")
    };
    (intent) => {
        event_type!(
            "IN ('intent_set', 'intent_ended', 'session_ended', 'workspace_removed', 'session_registered')"
        )
    };
    (refusal) => {
        event_type!("= 'write_refused'")
    };
    (grant) => {
        event_type!("= 'lease_granted'")
    };
    (history) => {
        event_type!(
            "IN ('interface_changed', 'session_prompted', 'remembered', 'forgotten', 'message_sent')"
        )
    };
    (moved) => {
        "CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.type') = 'interface_changed' AND json_extract(event_json, '$.notice.changes[0].evidence') = 'file_moved' END"
    };
    (forgotten) => {
        event_type!("= 'forgotten'")
    };
    (retracted) => {
        event_type!("= 'message_retracted'")
    };
}

macro_rules! generation_marker {
    () => {
        pred!(marker)
    };
}

pub(super) const GENERATION_MARKER_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_generation_marker ON events(seq) WHERE ",
    pred!(marker)
);

pub(super) const ANCHOR_LOOKUP: &str = concat!(
    "SELECT event_json FROM events WHERE seq < ?1 AND ",
    pred!(marker),
    " ORDER BY seq DESC LIMIT 1"
);

pub(super) const ANCHORS: &str = concat!(
    "SELECT event_json FROM events WHERE ",
    pred!(marker),
    " ORDER BY seq"
);

pub(super) const INTENT_EVENT_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_report_state ON events(seq) WHERE ",
    pred!(intent)
);

pub(super) const INTENT_EVENTS_BEFORE: &str = concat!(
    "SELECT event_json FROM events WHERE seq > ?1 AND seq < ?2 AND ",
    pred!(intent),
    " ORDER BY seq DESC LIMIT ?3"
);

pub(super) const COUNT_INDEXES: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_write_refused ON events(seq) WHERE ",
    pred!(refusal),
    ";\nCREATE INDEX IF NOT EXISTS events_grant_session ON events(",
    json_field!("$.lease.session_id"),
    ", seq) WHERE ",
    pred!(grant),
    ";"
);

pub(super) const REFUSAL_ROWS: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    pred!(refusal),
    " ORDER BY seq DESC LIMIT ?1"
);

pub(super) const REFUSAL_EARLIER: &str = concat!(
    "SELECT EXISTS(SELECT 1 FROM events WHERE seq < ?1 AND ",
    pred!(refusal),
    ")"
);

pub(super) const GRANTS_AFTER: &str = concat!(
    "SELECT event_json FROM events WHERE ",
    json_field!("$.lease.session_id"),
    " = ?1 AND seq > ?2 AND ",
    pred!(grant),
    " ORDER BY seq LIMIT ?3"
);

/// The newest grant of session ?1's lease ?2, among that session's grants.
pub(super) const GRANT_OF_LEASE: &str = concat!(
    "SELECT seq FROM events WHERE ",
    json_field!("$.lease.session_id"),
    " = ?1 AND ",
    pred!(grant),
    " AND json_extract(event_json, '$.lease.lease_id') = ?2 ORDER BY seq DESC LIMIT 1"
);

pub(super) const HISTORY_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_history ON events(seq) WHERE ",
    pred!(history)
);

pub(super) const HISTORY_BEFORE: &str = concat!(
    "SELECT seq, event_json FROM events WHERE seq < ?1 AND ",
    pred!(history),
    " ORDER BY seq DESC LIMIT ?2"
);

pub(super) const HISTORY_FOLLOWING: &str = concat!(
    "SELECT seq, event_json FROM events WHERE seq >= ?1 AND ",
    pred!(history),
    " AND json_extract(event_json, '$.type') IN ('remembered', 'forgotten', 'message_sent') ORDER BY seq LIMIT ?2"
);

pub(super) const MOVES_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_moves ON events(seq) WHERE ",
    pred!(moved)
);

pub(super) const MOVES_LOOKUP: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    pred!(moved),
    " ORDER BY seq DESC LIMIT ?1"
);

pub(super) const FORGOTTEN_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_forgotten ON events(json_extract(event_json, '$.note_id')) WHERE ",
    pred!(forgotten)
);

pub(super) const FORGETTING_LOOKUP: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    pred!(forgotten),
    " AND json_extract(event_json, '$.note_id') = ?1"
);

/// The newest sending of message ?2 in workspace ?1. The `history` index holds every
/// message sent, among a few thousand rows.
pub(super) const SENT_MESSAGE: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    pred!(history),
    r#" AND event_json LIKE '{"type":"message_sent",%'
        AND json_extract(event_json, '$.message.workspace_id') = ?1
        AND json_extract(event_json, '$.message.message_id') = ?2
        ORDER BY seq DESC LIMIT 1"#
);

pub(super) const RETRACTED_AFTER: &str = concat!(
    "SELECT EXISTS (SELECT 1 FROM events WHERE ",
    pred!(retracted),
    " AND json_extract(event_json, '$.message_id') = ?3
      AND seq > ?1 AND json_extract(event_json, '$.workspace_id') = ?2)"
);

pub(super) const RETRACTED_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_retracted ON events(json_extract(event_json, '$.message_id')) WHERE ",
    pred!(retracted)
);

pub(super) const RETRACTION_LOOKUP: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    pred!(retracted),
    " AND json_extract(event_json, '$.message_id') = ?1"
);
