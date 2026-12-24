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
    (sent) => {
        event_type!("= 'message_sent'")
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

pub(super) const DROP_INDEXES_OF_REMOVED: &str =
    "DROP INDEX IF EXISTS events_report_state; DROP INDEX IF EXISTS events_write_refused;
     DROP INDEX IF EXISTS events_grant_session; DROP INDEX IF EXISTS events_usage;
     DROP INDEX IF EXISTS events_git_trouble; DROP INDEX IF EXISTS receipts_conflict_seq;
     DROP INDEX IF EXISTS events_history; DROP INDEX IF EXISTS events_moves;
     DROP INDEX IF EXISTS events_forgotten;";

pub(super) const ANCHORS: &str = concat!(
    "SELECT event_json FROM events WHERE ",
    pred!(marker),
    " ORDER BY seq"
);

/// The newest sending of message ?2 in workspace ?1.
pub(super) const SENT_MESSAGE: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    pred!(sent),
    r#" AND json_extract(event_json, '$.message.workspace_id') = ?1
        AND json_extract(event_json, '$.message.message_id') = ?2
        ORDER BY seq DESC LIMIT 1"#
);

pub(super) const SENT_WHERE: &str = concat!(
    "SELECT seq, event_json FROM events WHERE ",
    pred!(sent),
    r#" AND json_extract(event_json, '$.message.workspace_id') = ?1
        AND json_extract(event_json, ?2) IS ?3
        ORDER BY seq DESC"#
);

pub(super) const RETRACTED_AFTER: &str = concat!(
    "SELECT EXISTS (SELECT 1 FROM events WHERE ",
    pred!(retracted),
    " AND json_extract(event_json, '$.message_id') = ?3
      AND seq > ?1 AND json_extract(event_json, '$.workspace_id') = ?2)"
);

pub(super) const GIVEN: &str = r#"SELECT event_json FROM events
     WHERE seq > ?1
       AND (event_json LIKE '{"type":"messages_read",%'
            OR event_json LIKE '{"type":"message_acknowledged",%')
       AND json_valid(event_json)
       AND CASE json_extract(event_json, '$.type')
           WHEN 'messages_read' THEN EXISTS (
               SELECT 1 FROM json_each(event_json, '$.messages') WHERE value = ?3)
           ELSE json_extract(event_json, '$.workspace_id') = ?2
               AND json_extract(event_json, '$.message_id') = ?3 END
     ORDER BY seq LIMIT ?4"#;

pub(super) const SENT_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_sent ON events(seq) WHERE ",
    pred!(sent)
);

pub(super) const RETRACTED_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_retracted ON events(json_extract(event_json, '$.message_id')) WHERE ",
    pred!(retracted)
);
