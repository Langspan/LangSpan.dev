//! Issue #332: the current client ignores a field it does not know at every
//! level of a response, except in the objects the store or a request also
//! carries, which stay strict (ADR 0015). Pure parsing of the committed
//! vectors: no daemon, socket or repository.

use langspan::protocol::{CAPABILITIES, Request, Response};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Places in the response vectors that still reject an unknown field, as
/// `fixture pointer` with each array index written `N`. Each is an object an
/// event or the derived state also carries (a lease, a session, a check
/// record, an interface change, a message's recipient, a recorded event and
/// the like), which the store replays; it stays strict until those readers
/// are tolerant.
const STRICT: &[&str] = &[
    "admitted-outcome-v10.json /outcome/lease",
    "adopted-outcome-v10.json /outcome/adoption",
    "adopted-response-v3.json /outcome/adoption",
    "adopted-response-v3.json /outcome/adoption/reason",
    "auto-check-outcome-v10.json /outcome/check",
    "between-steps-response-v4.json /outcome/interface_changes/N/changes/N",
    "branch-observed-outcome-v10.json /outcome/observation",
    "call-breaks-outcome-v10.json /outcome/breaks/N/after_arity",
    "call-breaks-outcome-v10.json /outcome/breaks/N/before_arity",
    "call-breaks-outcome-v10.json /outcome/breaks/N/call",
    "changes-outcome-v10.json /outcome/events/N",
    "check-recorded-outcome-v10.json /outcome/check",
    "check-recorded-outcome-v10.json /outcome/check/result",
    "checkout-observed-outcome-v10.json /outcome/change",
    "checkout-run-observed-outcome-v10.json /outcome/run",
    "checks-outcome-v10.json /outcome/checks/N/record",
    "checks-outcome-v10.json /outcome/checks/N/record/result",
    "conflict-outcome-v10.json /outcome/holders/N",
    "context-recorded-outcome-v10.json /outcome/context",
    "dashboard-outcome-v10.json /outcome/dashboard/checks/N/result",
    "dashboard-outcome-v10.json /outcome/dashboard/messages/N/to",
    "disk-observed-outcome-v10.json /outcome/observation",
    "disk-observed-outcome-v10.json /outcome/observation/after",
    "disk-observed-outcome-v10.json /outcome/observation/before",
    "events-outcome-v10.json /outcome/events/N",
    "examples-outcome-v10.json /outcome/examples/N/example",
    "examples-outcome-v10.json /outcome/examples/N/example/added/N",
    "examples-outcome-v10.json /outcome/examples/N/example/used/N",
    "events-response-v10.json /outcome/events/N",
    "events-response-v8.json /outcome/events/N",
    "events-response-v9.json /outcome/events/N",
    "holders-outcome-v10.json /outcome/holders/N",
    "intent-outcome-v10.json /outcome/intent",
    "interface-held-outcome-v10.json /outcome/changes/N/changes/N",
    "interface-observed-outcome-v10.json /outcome/notice",
    "interface-observed-outcome-v10.json /outcome/notice/changes/N",
    "keys-reported-outcome-v10.json /outcome/keys/N",
    "keys-reported-outcome-v10.json /outcome/keys/N/key",
    "landed-outcome-v10.json /outcome/landing",
    "landed-response-v5.json /outcome/landing",
    "landed-response-v6.json /outcome/landing",
    "landed-response-v6.json /outcome/landing/rebased/N",
    "message-briefing-response-v3.json /outcome/briefing/messages/N",
    "message-briefing-response-v3.json /outcome/briefing/messages/N/to",
    "message-sent-outcome-v10.json /outcome/message",
    "message-sent-outcome-v10.json /outcome/message/to",
    "message-shown-outcome-v10.json /outcome/message/to",
    "message-status-outcome-v10.json /outcome/status/to",
    "message-status-response-v3.json /outcome/status/to",
    "observed-outcome-v10.json /outcome/observation",
    "observed-outcome-v10.json /outcome/observation/concurrent_holders/N",
    "presence-outcome-v10.json /outcome/setting",
    "readiness-outcome-v10.json /outcome/check",
    "readiness-outcome-v10.json /outcome/check/result",
    "recall-response-v9.json /outcome/recall/notes/N/anchor",
    "recap-outcome-v10.json /outcome/recap/checks/N",
    "recap-outcome-v10.json /outcome/recap/checks/N/result",
    "recap-outcome-v10.json /outcome/recap/interface_changes/N",
    "recap-outcome-v10.json /outcome/recap/interface_changes/N/changes/N",
    "recap-outcome-v10.json /outcome/recap/landings/N",
    "recap-outcome-v10.json /outcome/recap/notes/N",
    "recap-outcome-v10.json /outcome/recap/publishing",
    "recap-outcome-v10.json /outcome/recap/scan_failure",
    "recap-outcome-v10.json /outcome/recap/teammates/N",
    "recap-outcome-v10.json /outcome/recap/teammates/N/publication",
    "recap-outcome-v10.json /outcome/recap/teammates/N/publication/work/N",
    "recent-briefing-response-v3.json /outcome/briefing/recent/interface_changes/N/changes/N",
    "remembered-outcome-v10.json /outcome/note",
    "reserved-outcome-v10.json /outcome/held/N",
    "reserved-outcome-v10.json /outcome/reservation",
    "remote-link-outcome-v10.json /outcome/link",
    "remote-outbox-outcome-v10.json /outcome/publication",
    "remote-outbox-outcome-v10.json /outcome/publication/work/N",
    "retracted-briefing-response-v3.json /outcome/briefing/retracted/N",
    "session-liveness-outcome-v10.json /outcome/liveness",
    "session-liveness-outcome-v10.json /outcome/liveness/process",
    "session-outcome-v10.json /outcome/session",
    "show-message-response-v3.json /outcome/message/to",
    "stale-base-outcome-v10.json /outcome/stale/N/current",
    "stale-base-outcome-v10.json /outcome/stale/N/read",
    "stale-base-response-v3.json /outcome/stale/N/current",
    "stale-base-response-v3.json /outcome/stale/N/read",
    "status-outcome-v10.json /outcome/state",
    "status-outcome-v10.json /outcome/state/intents/intent-1",
    "status-outcome-v10.json /outcome/state/leases/lease-1",
    "status-outcome-v10.json /outcome/state/sessions/claude-code.alice",
    "status-outcome-v10.json /outcome/state/workspaces/app",
    "status-records-outcome-v10.json /outcome/records/N/workspace",
    // These pane observations and stamps are also persisted in swarm events and snapshots.
    "swarm-outcome-v10.json /outcome/swarm/members/N/pane",
    "swarm-outcome-v10.json /outcome/swarm/members/N/pane/started",
    "swarm-outcome-v10.json /outcome/swarm/started",
    "trails-outcome-v10.json /outcome/trails/N/trail",
    "trails-response-v4.json /outcome/trails/N/trail",
    "trails-response-v4.json /outcome/trails/N/trail/checks/N",
    "trails-response-v4.json /outcome/trails/N/trail/checks/N/result",
    "trails-response-v4.json /outcome/trails/N/trail/edited/N",
    "trails-response-v4.json /outcome/trails/N/trail/edited/N/lines/N",
    "turn-busy-outcome-v10.json /outcome/holder",
    "turn-outcome-v10.json /outcome/turn",
    "turn-queue-outcome-v10.json /outcome/holder",
    "turn-unavailable-outcome-v10.json /outcome/holder",
    "turn-waiting-outcome-v10.json /outcome/holder",
    "unread-lines-outcome-v10.json /outcome/lines/N",
    "unread-lines-outcome-v10.json /outcome/lines/N/lines/N",
    "unread-lines-response-v3.json /outcome/lines/N",
    "unread-lines-response-v3.json /outcome/lines/N/lines/N",
    // A turn's token counts, which a `usage_recorded` event carries.
    "usage-outcome-v10.json /outcome/usage/rows/N/tokens",
    "usage-outcome-v10.json /outcome/usage/tokens",
    // Wake's records, which its events and the snapshot carry (ADR 0049).
    "wake-outcome-v10.json /outcome/wake",
    "wake-outcome-v10.json /outcome/wake/last",
    "wake-outcome-v10.json /outcome/wake/last/at",
    "wake-outcome-v10.json /outcome/wake/last/step",
    "wake-outcome-v10.json /outcome/wake/setting",
    "wake-outcome-v10.json /outcome/wake/starts/N",
    "workspace-git-outcome-v10.json /outcome/git",
    "workspace-moved-outcome-v10.json /outcome/workspace",
    "workspace-outcome-v10.json /outcome/workspace",
    "write-check-outcome-v10.json /outcome/check/paths/N/unread_lines/N/lines/N",
];

/// Every object in `value`, as JSON pointers.
fn objects(value: &Value, at: String, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            out.push(at.clone());
            for (key, child) in map {
                let key = key.replace('~', "~0").replace('/', "~1");
                objects(child, format!("{at}/{key}"), out);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                objects(child, format!("{at}/{index}"), out);
            }
        }
        _ => {}
    }
}

/// For each vector whose name contains one of `kinds`: checks that `reads`
/// accepts it as committed, then adds a field to each of its objects in turn.
/// Returns the places where `reads` rejected that and where it accepted it.
fn with_an_unknown_field(
    kinds: &[&str],
    reads: impl Fn(Value) -> Result<(), String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let (mut rejected, mut accepted) = (BTreeSet::new(), BTreeSet::new());
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !kinds.iter().any(|kind| name.contains(kind)) {
            continue;
        }
        let wire: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        reads(wire.clone()).unwrap_or_else(|error| panic!("{name} as committed: {error}"));
        let mut at = Vec::new();
        objects(&wire, String::new(), &mut at);
        for pointer in at {
            let mut extra = wire.clone();
            let object = extra
                .pointer_mut(&pointer)
                .unwrap()
                .as_object_mut()
                .unwrap();
            // A copy of a sibling: a map takes it as one more entry, and a
            // struct sees a field it does not know.
            let sibling = object.values().next().cloned().unwrap_or(json!(1));
            object.insert("from_a_later_build".into(), sibling);
            let generic: Vec<&str> = pointer
                .split('/')
                .map(|step| match step.parse::<usize>() {
                    Ok(_) => "N",
                    Err(_) => step,
                })
                .collect();
            let place = format!("{name} {}", generic.join("/"));
            match reads(extra) {
                Ok(()) => accepted.insert(place),
                Err(_) => rejected.insert(place),
            };
        }
    }
    (rejected, accepted)
}

#[test]
fn every_response_object_ignores_a_field_it_does_not_know_unless_stored() {
    let (rejected, accepted) = with_an_unknown_field(&["-outcome-v", "-response-v"], |wire| {
        serde_json::from_value::<Response>(wire)
            .map(drop)
            .map_err(|error| error.to_string())
    });
    assert!(accepted.len() > 300, "{} places accepted", accepted.len());
    let strict: BTreeSet<String> = STRICT.iter().map(|place| place.to_string()).collect();
    let newly: Vec<_> = rejected.difference(&strict).collect();
    assert!(
        newly.is_empty(),
        "a response object rejects a field it does not know; drop deny_unknown_fields from \
         its type if only responses carry it, or list it in STRICT if it is stored: {newly:#?}"
    );
    let tolerant: Vec<_> = strict.difference(&rejected).collect();
    assert!(
        tolerant.is_empty(),
        "now tolerant or gone from the vectors; remove from STRICT: {tolerant:#?}"
    );
}

/// Requests, which the daemon reads, and events, which the store replays,
/// reject an unknown field at every level.
#[test]
fn requests_and_events_reject_a_field_they_do_not_know_at_every_level() {
    let (requests, accepted) = with_an_unknown_field(&["-command-v", "-request-v"], |wire| {
        serde_json::from_value::<Request>(wire)
            .map(drop)
            .map_err(|error| error.to_string())
    });
    assert!(requests.len() > 150, "{} request places", requests.len());
    assert!(accepted.is_empty(), "requests accepted: {accepted:#?}");
    let (events, accepted) = with_an_unknown_field(&["-event-v"], |wire| {
        serde_json::from_value::<langspan_core::Event>(wire)
            .map(drop)
            .map_err(|error| error.to_string())
    });
    assert!(events.len() > 100, "{} event places", events.len());
    assert!(accepted.is_empty(), "events accepted: {accepted:#?}");
}

const UNDOCUMENTED_RESPONSE_FIELDS: &[&str] = &[
    "build_errors /outcome/briefing/checks/N/errors",
    "composition_table /outcome/lease/rebased_over",
    "intent_contracts /outcome/intent/parts",
    "intent_contracts /outcome/intent/reads",
    "intent_contracts /outcome/overlaps",
    "intent_overlaps /outcome/overlaps",
    "notice_recipients /outcome/recap/notice_recipients",
    "observed_unadmitted /outcome/report/hosts/N/counts/edits_observed_unadmitted",
    "observed_unadmitted /outcome/report/sessions/N/counts/edits_observed_unadmitted",
    "recap_since /outcome/recap/since",
    "reservations /outcome/briefing/reserved",
    "swarm_add /outcome/swarm/members/N/requested",
    "swarm_add /outcome/swarm/members/N/requested_wall_ms",
    "swarm_add /outcome/swarm/members/N/unstarted_reason",
    "swarm_observations /outcome/swarm/members/N/joined",
    "swarm_observations /outcome/swarm/members/N/waiting/wait_source",
    "swarm_wait_source /outcome/events/N/event/wait_source",
    "versioned_keys /outcome/lease/renamed_to",
];

fn added_fields(with: &Value, without: &Value, at: String, out: &mut BTreeSet<(String, String)>) {
    match (with, without) {
        (Value::Object(w), Value::Object(wo)) => {
            for (key, value) in w {
                let next = format!("{at}/{key}");
                match wo.get(key) {
                    None => {
                        out.insert((next, key.clone()));
                    }
                    Some(other) => added_fields(value, other, next, out),
                }
            }
        }
        (Value::Array(w), Value::Array(wo)) => {
            for (left, right) in w.iter().zip(wo.iter()) {
                added_fields(left, right, format!("{at}/N"), out);
            }
        }
        _ => {}
    }
}

fn documented_unversioned_rows(markdown: &str) -> Vec<Vec<String>> {
    let mut in_section = false;
    let mut rows = Vec::new();
    for line in markdown.lines() {
        if line.trim() == "### Fields added without a new version" {
            in_section = true;
            continue;
        }
        if !in_section {
            continue;
        }
        if line.starts_with("##") {
            break;
        }
        if !line.starts_with("| ") || line.starts_with("| Field |") || line.starts_with("| ---") {
            continue;
        }
        let tokens: Vec<String> = line
            .split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect();
        if !tokens.is_empty() {
            rows.push(tokens);
        }
    }
    rows
}

#[test]
fn response_fields_added_without_a_new_version_have_a_retries_and_recovery_row() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc = std::fs::read_to_string(root.join("docs/usage/retries-and-recovery.md")).unwrap();
    let rows = documented_unversioned_rows(&doc);
    assert!(
        !rows.is_empty(),
        "docs/usage/retries-and-recovery.md#fields-added-without-a-new-version must list response fields added without a new version; restore the section and table"
    );
    let mut undocumented = BTreeSet::new();
    let mut checked = 0usize;
    for entry in std::fs::read_dir(root.join("fixtures/capabilities")).unwrap() {
        let dir = entry.unwrap().path();
        if !dir.is_dir() {
            continue;
        }
        let cap = dir.file_name().unwrap().to_string_lossy().to_string();
        if !CAPABILITIES
            .iter()
            .any(|(name, since)| *name == cap && since.is_none())
        {
            continue;
        }
        let with_path = dir.join("with.json");
        let without_path = dir.join("without.json");
        if !with_path.is_file() || !without_path.is_file() {
            continue;
        }
        let with: Value = serde_json::from_slice(&std::fs::read(&with_path).unwrap()).unwrap();
        let without: Value =
            serde_json::from_slice(&std::fs::read(&without_path).unwrap()).unwrap();
        let _: Response = serde_json::from_value(with.clone()).unwrap();
        let _: Response = serde_json::from_value(without.clone()).unwrap();
        let outcome = with["outcome"]["type"].as_str().unwrap_or_default();
        checked += 1;
        let mut fields = BTreeSet::new();
        added_fields(&with, &without, String::new(), &mut fields);
        for (pointer, field) in fields {
            let documented = rows.iter().any(|tokens| {
                tokens.iter().any(|token| token == &field)
                    && tokens.iter().any(|token| token == &cap || token == outcome)
            });
            if !documented {
                undocumented.insert(format!("{cap} {pointer}"));
            }
        }
    }
    assert!(checked >= 10, "only {checked} capability vectors checked");
    let allowed: BTreeSet<String> = UNDOCUMENTED_RESPONSE_FIELDS
        .iter()
        .map(|entry| entry.to_string())
        .collect();
    let missing: Vec<_> = undocumented.difference(&allowed).collect();
    assert!(
        missing.is_empty(),
        "response fields added without a new protocol version need a row in \
         docs/usage/retries-and-recovery.md#fields-added-without-a-new-version; \
         add a row naming each capability and field: {missing:#?}"
    );
    let stale: Vec<_> = allowed.difference(&undocumented).collect();
    assert!(
        stale.is_empty(),
        "now documented or gone from fixtures/capabilities; remove from \
         UNDOCUMENTED_RESPONSE_FIELDS in tests/tolerant_responses.rs: {stale:#?}"
    );
}
