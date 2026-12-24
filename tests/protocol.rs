use langspan::protocol::{CAPABILITIES, Request, Response, encode, read_frame};
use langspan_core::{Briefing, Command, Outcome};
use std::collections::BTreeSet;
use std::path::Path;

/// A committed vector: its text, exactly as it is on the wire.
fn wire(name: &str) -> String {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    std::fs::read_to_string(fixtures.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn read<T: serde::de::DeserializeOwned>(text: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{error}: {text}"))
}

fn command(name: &str) -> Command {
    read::<Request>(&wire(name)).command
}

fn outcome(name: &str) -> Outcome {
    read::<Response>(&wire(name)).outcome
}

fn briefing(name: &str) -> Briefing {
    match outcome(name) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{name}: {other:?}"),
    }
}

/// The vector `name` with `found`, which it has, written as `instead`.
fn edited(name: &str, found: &str, instead: &str) -> String {
    let text = wire(name);
    assert!(text.contains(found), "{name} has no {found}");
    text.replace(found, instead)
}

/// The vector `name` as a build without `field` writes it. This build
/// encodes what it reads from that without the field too.
fn before<T: serde::de::DeserializeOwned + serde::Serialize>(name: &str, field: &str) -> T {
    let text = edited(name, field, "");
    let read: T = read(&text);
    let encoded = String::from_utf8(encode(&read).unwrap()).unwrap();
    assert_eq!(encoded, text, "{name}");
    read
}

/// Every request and response vector reads as the version its name says and
/// encodes to its own bytes.
#[test]
fn every_vector_encodes_to_the_bytes_it_was_read_from() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut walked = 0;
    for entry in std::fs::read_dir(fixtures).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let Some((kind, version)) = name.trim_end_matches(".json").rsplit_once("-v") else {
            continue;
        };
        let (read_as, encoded) = if kind.ends_with("request") {
            let request: Request = read(&wire(&name));
            (request.version, encode(&request))
        } else if kind.ends_with("response") {
            let response: Response = read(&wire(&name));
            (response.version, encode(&response))
        } else {
            continue;
        };
        assert_eq!(read_as.to_string(), version, "{name}");
        let encoded = String::from_utf8(encoded.unwrap()).unwrap();
        assert_eq!(encoded, wire(&name), "{name}");
        walked += 1;
    }
    assert!(walked >= 99, "{walked} vectors");
}

/// A table of vectors to edit: on each line, a vector's name, some of its
/// text, and a field this build does not know to add after that text.
fn with_unknown_fields(table: &str) -> Vec<(String, String)> {
    assert!(
        !table.trim().is_empty(),
        "a table without rows checks nothing"
    );
    let row = |line: &str| {
        let [name, after, field] = line.split_whitespace().collect::<Vec<_>>()[..] else {
            panic!("{line}");
        };
        let text = edited(name, after, &format!("{after}{field}"));
        (format!("{name} with {field}"), text)
    };
    table.trim().lines().map(row).collect()
}

/// A request, and the parts of a response that ask for something, refuse a
/// field this build does not know.
#[test]
fn an_unknown_field_in_a_request_or_a_strict_answer_is_refused() {
    let rows = with_unknown_fields(
        r#"
adopt-request-v10.json               "op":"adopt"            ,"paths":["a.txt"]
version-request-v10.json             "op":"version"          ,"check":true
prompt-targets-request-v10.json      "paths":["src/http.rs"] ,"prompt":"x"
presence-request-v10.json            "paths":["src/auth"]    ,"pattern":"x"
presence-request-v10.json            "paths":["src/auth"]    ,"command":"x"
presence-request-v10.json            "paths":["src/auth"]    ,"glob":"x"
ack-message-request-v10.json         "op":"ack_message"      ,"all":true
show-message-request-v10.json        "message_id":"msg-1"    ,"session_id":"x"
message-status-request-v10.json      "message_id":"m-9"      ,"session_id":"x"
retract-message-request-v10.json     "message_id":null       ,"all":true
admit-regions-request-v10.json       "end_line":13           ,"allow":true
graph-import-request-v10.json        "apply":true            ,"x":1
unread-lines-response-v10.json       "age_ms":2000           ,"allow":true
message-briefing-response-v10.json   "kind":"next_session"   ,"all":true
retracted-briefing-response-v10.json "cut":true              ,"all":1
"#,
    );
    for (row, text) in rows {
        let error = if row.contains("-request-") {
            serde_json::from_str::<Request>(&text).err()
        } else {
            serde_json::from_str::<Response>(&text).err()
        };
        let error = error.unwrap_or_else(|| panic!("read {row}")).to_string();
        assert!(error.contains("unknown field"), "{row}: {error}");
    }
}

/// Any other part of a response reads as it does without the field.
#[test]
fn an_unknown_field_in_an_answer_is_ignored() {
    let rows = with_unknown_fields(
        r#"
briefing-response-v10.json            "changed":true       ,"allow":true
recent-briefing-response-v10.json     "window_ms":14400000 ,"summary":"x"
graph-context-response-v10.json       "truncated":false    ,"prompt":"x"
compaction-response-v10.json          "receipts":61204     ,"x":1
graph-blind-spots-response-v10.json   "files":10           ,"x":1
graph-path-response-v10.json          "edge":"defines"     ,"x":1
graph-symbol-detail-response-v10.json "count":1            ,"x":1
status-line-response-v10.json         "refusals_today":2   ,"paths":["src/api.rs"]
"#,
    );
    for (row, text) in rows {
        let known: Response = read(&wire(row.split(' ').next().unwrap()));
        assert_eq!(read::<Response>(&text), known, "{row}");
    }
}

/// A read and a refusal grant nothing: neither answer has a lease.
#[test]
fn the_answers_to_reads_and_refusals_hold_no_lease() {
    for name in [
        "stale-base-response-v10.json",
        "unread-lines-response-v10.json",
        "graph-context-response-v10.json",
        "version-response-v10.json",
        "status-line-response-v10.json",
    ] {
        assert_eq!(read::<Response>(&wire(name)).lease_valid, None, "{name}");
    }
}

/// A lease in an answer says separately whether it was replayed and
/// whether it is still valid.
#[test]
fn the_oldest_vectors_keep_their_meaning() {
    assert_eq!(
        command("admit-request-v10.json"),
        Command::Admit {
            session_id: "alice".into(),
            paths: vec!["src/api.rs".into()],
            ttl_ms: 5000
        }
    );
    let replayed: Response = read(&wire("admitted-response-v10.json"));
    assert!(replayed.replayed);
    assert_eq!(replayed.lease_valid, Some(false));
    assert!(matches!(replayed.outcome, Outcome::Admitted { .. }));
    assert!(matches!(
        command("observe-request-v10.json"),
        Command::Observe {
            result: langspan_core::ToolResult::Succeeded,
            lease_id: Some(_),
            ..
        }
    ));
    assert!(matches!(
        command("admit-tool-request-v10.json"),
        Command::AdmitTool { .. }
    ));
    assert!(matches!(
        command("changes-request-v10.json"),
        Command::Changes { .. }
    ));
    assert!(matches!(
        command("disk-request-v10.json"),
        Command::ObserveDisk { .. }
    ));
    let changes: Response = read(&wire("changes-response-v10.json"));
    assert!(!changes.replayed);
    assert!(
        matches!(changes.outcome, Outcome::Changes { events, scan: Some(scan) }
        if events.is_empty() && scan.workspace_id == "work" && scan.generation == 2)
    );
}

/// Each field `admit_tool` gained is empty in the vectors from before it.
#[test]
fn the_admission_vectors_keep_their_meaning() {
    assert!(
        matches!(command("admit-base-request-v10.json"), Command::AdmitTool { base, overwrites, .. }
            if base.len() == 1 && overwrites.is_empty())
    );
    assert!(
        matches!(command("admit-tool-request-v10.json"), Command::AdmitTool { base, .. } if base.is_empty())
    );
    assert!(
        matches!(command("admit-overwrites-request-v10.json"), Command::AdmitTool { overwrites, .. }
            if overwrites[0].session_id == "claude-code.alice")
    );
    assert!(
        matches!(command("admit-whole-file-request-v10.json"), Command::AdmitTool { whole_file, .. }
            if whole_file == ["src/api.rs"])
    );
    assert!(
        matches!(command("admit-tool-command-v10.json"), Command::AdmitTool { whole_file, .. }
            if whole_file.is_empty())
    );
    let Command::AdmitTool { regions, .. } = command("admit-regions-request-v10.json") else {
        panic!("an admission");
    };
    assert_eq!(regions.len(), 2);
    assert!(matches!(
        &regions[1].regions[0],
        langspan_core::Region::Symbol { key, start_line: 12, .. } if key == &["Store", "open"]
    ));
    assert!(
        matches!(outcome("stale-base-response-v10.json"), Outcome::StaleBase { stale, .. }
        if stale[0].changed_by.as_deref() == Some("codex.bob"))
    );
    assert!(
        matches!(outcome("unread-lines-response-v10.json"), Outcome::UnreadLines { lines }
        if lines[0].lines[0].start_line == 3)
    );
}

#[test]
fn the_adoption_vectors_keep_their_meaning() {
    use langspan_core::{AdoptReason, Adoption};
    assert_eq!(
        command("adopt-request-v10.json"),
        Command::Adopt {
            session_id: "claude-code.bob".into(),
            from: "claude-code.alice".into(),
            same_task: false,
        }
    );
    assert_eq!(
        outcome("adopted-response-v10.json"),
        Outcome::Adopted {
            adoption: Adoption {
                from: "claude-code.alice".into(),
                session_id: "claude-code.bob".into(),
                workspace_id: "work".into(),
                reason: Some(AdoptReason::SameTask {}),
                at_ms: 5000,
                generation: 2,
            },
            root: "/repos/work".into(),
            recorded: true,
            live: Vec::new(),
            earlier: Vec::new(),
            kept: Vec::new(),
        }
    );
}

/// What a request for a briefing asks beyond the plain one is absent from
/// the plain one, and off.
#[test]
fn the_briefing_request_vectors_keep_their_meaning() {
    assert!(matches!(
        command("brief-request-v10.json"),
        Command::Brief {
            max_peers: 6,
            recent: false,
            recent_window_ms: None,
            left,
            ..
        } if left.is_empty()
    ));
    assert!(matches!(
        command("brief-command-v10.json"),
        Command::Brief { confirm: false, .. }
    ));
    assert!(matches!(
        command("brief-recent-request-v10.json"),
        Command::Brief {
            recent: true,
            recent_window_ms: Some(14_400_000),
            mid_turn: false,
            ..
        }
    ));
    assert!(matches!(
        command("left-work-brief-request-v10.json"),
        Command::Brief { left, .. } if left == ["claude-code.alice"]
    ));
    assert!(matches!(
        command("brief-mid-turn-request-v10.json"),
        Command::Brief { mid_turn: true, .. }
    ));
}

#[test]
fn the_briefing_vectors_keep_their_meaning() {
    use langspan_core::{PresenceKind, Recipient};
    let plain = briefing("briefing-response-v10.json");
    assert!(plain.changed);
    assert_eq!(plain.peers[0].overlap, ["src/api.rs"]);
    assert!(!plain.peers[0].same_workspace);

    let recent = briefing("recent-briefing-response-v10.json")
        .recent
        .unwrap();
    assert_eq!(recent.changed_paths[0].sessions, 2);
    assert!(recent.changed_paths[1].elsewhere);
    assert_eq!(recent.contested_paths[0].refusals, 1);
    assert_eq!(recent.left_uncommitted[0].paths, ["src/store.rs"]);
    assert_eq!(recent.omitted, 3);

    let messages = briefing("message-briefing-response-v10.json").messages;
    assert_eq!(messages.len(), 2);
    assert_eq!(
        messages[1].to,
        Recipient::NextSession { reserved_for: None }
    );
    let retracted = briefing("retracted-briefing-response-v10.json").retracted;
    assert_eq!(retracted.len(), 1);
    assert!(retracted[0].cut);

    let looking = &briefing("presence-briefing-response-v10.json").peers[0].looking;
    assert_eq!(looking[0].path, "src/auth.rs");
    assert_eq!(looking[0].kind, PresenceKind::Read);
    assert_eq!(looking[1].age_s, 200);
    let targeted = &briefing("target-briefing-response-v10.json").peers[0];
    assert_eq!(targeted.target_overlap, ["src/http.rs"]);
    assert!(briefing("same-task-briefing-response-v10.json").peers[0].same_task);
    assert!(briefing("place-told-briefing-response-v10.json").peers[0].place_told);
}

/// Issues #537 and #624: what a briefing says of a peer is additive. From a
/// daemon or stored receipt without the field, the peer reads as having
/// none: not on the same task, and its place untold, so it is said again.
#[test]
fn a_peers_later_fields_are_off_in_a_briefing_from_before_them() {
    let peer = |name: &str, field: &str| match before::<Response>(name, field).outcome {
        Outcome::Briefing { mut briefing } => briefing.peers.remove(0),
        other => panic!("{name}: {other:?}"),
    };
    let targets = r#","target_overlap":["src/http.rs"]"#;
    let targeted = peer("target-briefing-response-v10.json", targets);
    assert!(targeted.target_overlap.is_empty());
    let looking = r#","looking":[{"path":"src/auth.rs","kind":"read","age_s":180},{"path":"src/session","kind":"search","age_s":200}]"#;
    let present = peer("presence-briefing-response-v10.json", looking);
    assert!(present.looking.is_empty());
    let same_task = r#","same_task":true"#;
    assert!(!peer("same-task-briefing-response-v10.json", same_task).same_task);
    let place_told = r#","place_told":true"#;
    assert!(!peer("place-told-briefing-response-v10.json", place_told).place_told);
}

#[test]
fn the_session_request_vectors_keep_their_meaning() {
    assert_eq!(
        command("prompt-targets-request-v10.json"),
        Command::SetPromptTargets {
            session_id: "codex.bob".into(),
            paths: vec!["src/http.rs".into()],
        }
    );
    assert_eq!(
        command("presence-request-v10.json"),
        Command::ObservePresence {
            session_id: "claude-code.alice".into(),
            kind: langspan_core::PresenceKind::Search,
            paths: vec!["src/auth".into()],
        }
    );
    assert_eq!(
        command("set-presence-request-v10.json"),
        Command::SetPresence {
            session_id: "claude-code.alice".into(),
            shown: false,
            window_ms: 600_000,
        }
    );
    assert_eq!(
        command("record-refusal-request-v10.json"),
        Command::RecordRefusal {
            session_id: "claude-code.alice".into(),
            kind: langspan_core::RefusalKind::CommitHeld,
            paths: vec!["src/api.rs".into()],
            peer_session_id: Some("codex.bob".into()),
            renamed: Vec::new(),
        }
    );
}

#[test]
fn the_message_request_vectors_keep_their_meaning() {
    assert!(matches!(
        command("send-message-request-v10.json"),
        Command::SendMessage { to: Some(to), from: Some(_), .. } if to == "claude-code.alice"
    ));
    assert!(matches!(
        command("broadcast-request-v10.json"),
        Command::SendMessage {
            to: None,
            from: None,
            ..
        }
    ));
    assert!(matches!(
        command("handoff-request-v10.json"),
        Command::Handoff { paths, .. } if paths.len() == 1
    ));
    assert!(matches!(
        command("ack-message-request-v10.json"),
        Command::AckMessage { message_id, .. } if message_id == "msg-1"
    ));
    assert!(matches!(
        command("show-message-request-v10.json"),
        Command::ShowMessage { workspace_id, message_id }
            if workspace_id == "app" && message_id == "msg-1"
    ));
    assert!(matches!(
        command("message-status-request-v10.json"),
        Command::MessageStatus { workspace_id, from: Some(from), message_id: Some(id) }
            if workspace_id == "demo" && from == "codex.bob" && id == "m-9"
    ));
    let last: Request = read(
        r#"{"version":10,"request_id":"read","command":{"op":"message_status","workspace_id":"demo"}}"#,
    );
    assert!(matches!(
        last.command,
        Command::MessageStatus {
            from: None,
            message_id: None,
            ..
        }
    ));
    assert!(matches!(
        command("retract-message-request-v10.json"),
        Command::RetractMessage { from: Some(from), message_id: None, .. } if from == "codex.bob"
    ));
    assert!(matches!(
        command("retract-message-by-id-request-v10.json"),
        Command::RetractMessage { from: None, message_id: Some(id), .. } if id == "m-9"
    ));
}

#[test]
fn the_message_answer_vectors_keep_their_meaning() {
    use langspan_core::{Delivery, MessageState, RecipientState};
    assert!(matches!(
        outcome("show-message-response-v10.json"),
        Outcome::MessageShown { message } if message.paths == ["src/api.rs"] && !message.retracted
    ));
    let Outcome::MessageStatus { status } = outcome("message-status-response-v10.json") else {
        panic!("a message status");
    };
    assert_eq!(status.state, MessageState::Pending);
    assert_eq!(status.recipients[0].via, Some(Delivery::Briefing));
    assert_eq!(status.recipients[2].status, RecipientState::Ended);
    assert!(matches!(
        outcome("retract-message-response-v10.json"),
        Outcome::MessageRetracted { withdrawn_unread, told_to_disregard, .. }
            if withdrawn_unread == ["codex.carol"] && told_to_disregard == ["claude-code.alice"]
    ));
}

#[test]
fn the_daemon_and_store_vectors_keep_their_meaning() {
    assert_eq!(command("version-request-v10.json"), Command::Version);
    assert_eq!(
        outcome("version-response-v10.json"),
        Outcome::Version {
            version: "0.4.0".into(),
            pid: 4242
        }
    );
    assert_eq!(
        command("status-line-request-v10.json"),
        Command::StatusLine {
            root: "/repos/app".into(),
            from_ms: 1_795_564_800_000,
        }
    );
    assert!(matches!(
        outcome("status-line-response-v10.json"),
        Outcome::StatusLine { line }
            if line.text() == "langspan · 3 sessions here · 2 refusals today"
    ));
    let compact = |keep_days, apply| Command::Compact { keep_days, apply };
    assert_eq!(command("compact-request-v10.json"), compact(90, true));
    let dry: Request =
        read(r#"{"version":10,"request_id":"read","command":{"op":"compact","keep_days":30}}"#);
    assert_eq!(dry.command, compact(30, false));
    assert!(matches!(
        outcome("compaction-response-v10.json"),
        Outcome::Compaction { report }
            if report.snapshot_seq == Some(812_440) && report.held_by.as_deref().unwrap().contains("lease-7")
    ));
    let sent = "remote-sent-since-response-v10.json";
    assert!(matches!(
        outcome(sent),
        Outcome::RemoteSent {
            since_ms: Some(1_788_134_400_000),
            ..
        }
    ));
    let earlier: Response = read(&edited(sent, r#","since_ms":1788134400000"#, ""));
    assert!(matches!(
        earlier.outcome,
        Outcome::RemoteSent { since_ms: None, .. }
    ));
}

#[test]
fn the_index_read_vectors_keep_their_meaning() {
    assert!(matches!(
        command("graph-context-request-v10.json"),
        Command::GraphContext { names, limit: 3, .. } if names == ["upload", "gate"]
    ));
    let Outcome::GraphContext { matches, coverage } = outcome("graph-context-response-v10.json")
    else {
        panic!("a code context");
    };
    assert_eq!(matches[0].definitions[0].path, "src/upload.rs");
    assert_eq!(matches[0].mentioned_in, ["src/main.rs"]);
    assert!(coverage.scanned);
    assert_eq!(coverage.blind_in_scope, 0, "absent before blind spots");

    assert!(matches!(
        command("graph-blind-spots-request-v10.json"),
        Command::GraphBlindSpots { workspace_id, limit: 50 } if workspace_id == "app"
    ));
    let Outcome::GraphBlindSpots {
        blind_spots,
        coverage,
        scan_failure,
        truncated,
    } = outcome("graph-blind-spots-response-v10.json")
    else {
        panic!("blind spots");
    };
    assert_eq!(blind_spots.partial[0].since_ms, 1_700_000_000_000);
    assert_eq!(blind_spots.unsupported_languages[0].files, 10);
    assert_eq!((coverage.blind_in_scope, truncated), (3, false));
    assert!(scan_failure.is_none(), "absent when no scan failed");

    let symbol = "graph-symbol-detail-request-v10.json";
    assert!(matches!(
        command(symbol),
        Command::GraphSymbol { name, limit: 10, detail: true, .. } if name == "upload"
    ));
    assert!(matches!(
        before::<Request>(symbol, r#","detail":true"#).command,
        Command::GraphSymbol { detail: false, .. }
    ));
    let Outcome::Graph {
        symbols,
        resolution,
        ..
    } = outcome("graph-symbol-detail-response-v10.json")
    else {
        panic!("a symbol");
    };
    assert_eq!(resolution.as_deref(), Some("name"));
    let symbol = &symbols[0];
    assert_eq!(symbol.calls.as_ref().unwrap()[0].count, 2);
    assert_eq!(symbol.callers.as_ref().unwrap().sites.len(), 2);
    assert_eq!(symbol.notes.as_ref().unwrap()[0].id, "note-1");
    assert_eq!(symbol.last_check.as_ref().unwrap().result, "passed");
}

/// An impact request says what it asks beyond the plain one, and its
/// encoding is its own text either way.
#[test]
fn an_impact_request_is_one_deep_and_silent_on_blind_spots_unless_it_asks() {
    for (asked, blind, deep) in [
        ("", false, 1),
        (r#","blind_in_scope":true"#, true, 1),
        (r#","blind_in_scope":true,"depth":2"#, true, 2),
    ] {
        let text = format!(
            r#"{{"version":10,"request_id":"read","command":{{"op":"graph_impact","workspace_id":"app","path":"src/a.rs","limit":10{asked}}}}}"#
        );
        let request: Request = read(&text);
        assert!(
            matches!(request.command, Command::GraphImpact { blind_in_scope, depth, .. }
                if (blind_in_scope, depth) == (blind, deep)),
            "{asked}: {request:?}"
        );
        assert_eq!(
            encode(&request).unwrap(),
            format!("{text}\n").as_bytes(),
            "{asked}"
        );
    }
}

/// Roadmap D3: `graph_path` and `graph_map` requests and answers.
#[test]
fn the_path_and_map_vectors_keep_their_meaning() {
    let path = "graph-path-request-v10.json";
    assert_eq!(
        command(path),
        Command::GraphPath {
            workspace_id: "app".into(),
            from: "handler".into(),
            to: "save".into(),
            max_hops: 4,
        }
    );
    let plain: Request = read(&edited(path, r#","max_hops":4"#, ""));
    assert!(matches!(
        plain.command,
        Command::GraphPath { max_hops: 4, .. }
    ));
    let Outcome::GraphPath {
        paths,
        edges_visited,
        truncated,
        ..
    } = outcome("graph-path-response-v10.json")
    else {
        panic!("a path");
    };
    assert_eq!((paths.len(), edges_visited, truncated), (1, 2, false));
    assert_eq!(paths[0].steps[2].edge, "defines");
    assert_eq!(paths[0].steps[2].callee, None, "absent on the last step");
    assert_eq!(paths[0].steps[1].resolution, "path");

    let map = "graph-map-request-v10.json";
    assert_eq!(
        command(map),
        Command::GraphMap {
            workspace_id: "app".into(),
            depth: 1,
        }
    );
    let plain: Request = read(&edited(map, r#","depth":1"#, ""));
    assert!(matches!(plain.command, Command::GraphMap { depth: 1, .. }));
    let Outcome::GraphMap { areas, edges, .. } = outcome("graph-map-response-v10.json") else {
        panic!("a map");
    };
    assert_eq!((areas.len(), edges.len()), (2, 2));
    assert_eq!((edges[1].kind.as_str(), edges[1].count), ("imports", 1));
}

#[test]
fn the_index_copy_vectors_keep_their_meaning() {
    assert!(matches!(
        command("graph-export-request-v10.json"),
        Command::GraphExport { workspace_id, path }
            if workspace_id == "app" && path == "/srv/index.jsonl"
    ));
    assert!(matches!(
        outcome("graph-export-response-v10.json"),
        Outcome::GraphExported {
            files: 3912,
            partial_files: 2,
            ..
        }
    ));
    let import = "graph-import-request-v10.json";
    assert!(matches!(
        command(import),
        Command::GraphImport { apply: true, .. }
    ));
    assert!(matches!(
        before::<Request>(import, r#","apply":true"#).command,
        Command::GraphImport { apply: false, .. }
    ));
    assert!(matches!(
        outcome("graph-import-response-v10.json"),
        Outcome::GraphImported {
            applied: true,
            loaded: 3870,
            different: 42,
            ..
        }
    ));
}

/// Each refusal event is stored as its own line of JSON.
#[test]
fn the_refusal_event_vectors_keep_their_meaning() {
    use langspan_core::{Event, RefusalKind};
    let event = |name: &str| {
        let event: Event = read(&wire(name));
        let stored = serde_json::to_string(&event).unwrap();
        assert_eq!(format!("{stored}\n"), wire(name), "{name}");
        event
    };
    assert!(matches!(
        event("write-refused-plain-v10.json"),
        Event::WriteRefused {
            kind: RefusalKind::Conflict,
            at_ms: 5000,
            ..
        }
    ));
    let peer = r#""peer_session_id":"codex.bob","#;
    read::<Event>(&edited("write-refused-plain-v10.json", peer, ""));
    assert!(matches!(
        event("write-refused-digest-v10.json"),
        Event::WriteRefused {
            kind: RefusalKind::StaleBase,
            input_digest: Some(digest),
            ..
        } if digest.len() == 64
    ));
    let Event::WriteRefused {
        kind: RefusalKind::RenameHeld,
        renamed,
        ..
    } = event("write-refused-rename-held-v10.json")
    else {
        panic!("a held rename");
    };
    let names: Vec<_> = renamed
        .iter()
        .map(|held| (held.name.as_str(), held.to.as_deref()))
        .collect();
    assert_eq!(
        names,
        [("parse_config", Some("load_config")), ("old_helper", None)]
    );
}

#[test]
fn frames_are_bounded_and_require_newline() {
    assert!(read_frame(&b"{}"[..]).is_err());
    assert!(read_frame(vec![b'a'; 65_537].as_slice()).is_err());
    assert_eq!(read_frame(&b"{}\nignored"[..]).unwrap(), b"{}\n");
}

#[test]
fn typed_contract_rejects_unknown_fields() {
    assert!(
        serde_json::from_str::<Request>(
            r#"{"version":10,"request_id":"r","extra":true,"command":{"op":"status"}}"#
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<Request>(
            r#"{"version":10,"request_id":"r","command":{"op":"status","allow":true}}"#
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<Request>(
            r#"{"version":10,"request_id":"r","command":{"op":"dashboard","all":true}}"#
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<Request>(
            r#"{"version":10,"request_id":"r","command":{"op":"dashboard"}}"#
        )
        .is_ok()
    );
}

#[test]
fn message_events_recorded_before_delivery_receipts_still_read() {
    use langspan_core::Event;
    let sent: Event = serde_json::from_str(
        r#"{"type":"message_sent","message":{"message_id":"m1","workspace_id":"app","from":null,"to":{"kind":"everyone"},"text":"hi","paths":[]}}"#,
    )
    .unwrap();
    assert!(matches!(
        sent,
        Event::MessageSent {
            at_ms: None,
            generation: None,
            ..
        }
    ));
    let acknowledged: Event = serde_json::from_str(
        r#"{"type":"message_acknowledged","workspace_id":"app","message_id":"m1","session_id":"codex.bob"}"#,
    )
    .unwrap();
    assert!(matches!(
        acknowledged,
        Event::MessageAcknowledged {
            via: None,
            at_ms: None,
            generation: None,
            ..
        }
    ));
    let json = r#"{"type":"message_acknowledged","workspace_id":"app","message_id":"m1","session_id":"codex.bob","via":"mcp_brief","at_ms":5,"generation":2}"#;
    let event: Event = serde_json::from_str(json).unwrap();
    assert_eq!(serde_json::to_string(&event).unwrap(), json);
    let brief = r#"{"version":10,"request_id":"b","command":{"op":"brief","session_id":"s","max_peers":4,"deliver":true,"mcp":true}}"#;
    let request: Request = serde_json::from_str(brief).unwrap();
    assert!(matches!(request.command, Command::Brief { mcp: true, .. }));
    assert_eq!(encode(&request).unwrap(), format!("{brief}\n").into_bytes());
}

/// Roadmap C9: a session end carrying the journal's facts for its trail, a
/// trail listing request, and its answer. An end without `trail`, as an
/// earlier client sends it, still reads.
#[test]
fn the_trail_vectors_keep_their_meaning() {
    let Command::SessionEnd {
        session_id,
        trail: Some(trail),
    } = command("session-end-trail-request-v10.json")
    else {
        panic!("a session end with its trail");
    };
    assert_eq!(session_id, "claude-code.alice");
    assert_eq!(trail.edited[0].lines[0].end_line, 72);
    assert_eq!(trail.uncommitted, ["src/upload.rs", "tests/upload.rs"]);
    let earlier: Request = read(
        r#"{"version":10,"request_id":"e","command":{"op":"session_end","session_id":"claude-code.alice"}}"#,
    );
    assert!(matches!(
        earlier.command,
        Command::SessionEnd { trail: None, .. }
    ));
    assert_eq!(
        command("trail-request-v10.json"),
        Command::Trails {
            workspace_id: "demo".into(),
            limit: Some(4),
        }
    );
    let Outcome::Trails { trails, .. } = outcome("trails-response-v10.json") else {
        panic!("a trail listing");
    };
    assert_eq!(trails[0].age_ms, Some(1_200_000));
    let trail = &trails[0].trail;
    assert_eq!(
        trail.checks[0].result,
        langspan_core::CheckResult::Passed {}
    );
    assert_eq!(trail.taken_by.as_deref(), Some("codex.bob"));
}

/// Issue #214: a between-step watcher's ask and the answer that tells it a
/// notice. `stops` is absent from a first ask.
#[test]
fn the_between_steps_vectors_keep_their_meaning() {
    let asked = |command: &str| {
        let text = format!(r#"{{"version":10,"request_id":"w","command":{command}}}"#);
        read::<Request>(&text)
    };
    let watch = |stops, prompt_id: Option<&str>| Command::BetweenSteps {
        session_id: "claude-code.alice".into(),
        stops,
        prompt_id: prompt_id.map(str::to_owned),
    };
    assert_eq!(
        command("between-steps-request-v10.json"),
        watch(Some(3), Some("38ca4096-2385-4d27-97e1-59b74594c136"))
    );
    let first = asked(r#"{"op":"between_steps","session_id":"claude-code.alice"}"#);
    assert_eq!(first.command, watch(None, None));
    let shown =
        r#"{"op":"interface_shown","session_id":"claude-code.alice","notice_ids":["n1","n2"]}"#;
    let request = asked(shown);
    assert_eq!(
        request.command,
        Command::InterfaceShown {
            session_id: "claude-code.alice".into(),
            notice_ids: vec!["n1".into(), "n2".into()],
        }
    );
    assert_eq!(serde_json::to_string(&request.command).unwrap(), shown);
    let stop = asked(r#"{"op":"session_stop","session_id":"claude-code.alice","prompt_id":"p1"}"#);
    assert!(matches!(
        stop.command,
        Command::SessionStop { prompt_id: Some(id), .. } if id == "p1"
    ));
    let older = asked(r#"{"op":"session_stop","session_id":"claude-code.alice"}"#);
    assert!(matches!(
        older.command,
        Command::SessionStop {
            prompt_id: None,
            ..
        }
    ));
    let Outcome::BetweenSteps {
        open,
        stops,
        interface_changes,
        ..
    } = outcome("between-steps-response-v10.json")
    else {
        panic!("a between-steps answer");
    };
    assert!(open);
    assert_eq!(stops, 3);
    assert_eq!(interface_changes[0].affected, ["src/main.rs"]);
}

/// Roadmap A11's golden vectors: the hook's `outline_read` request, the
/// `read_outline` answer, and an event page with `read_outlined`.
#[test]
fn the_outline_vectors_keep_their_meaning() {
    assert_eq!(
        command("outline-read-request-v10.json"),
        Command::OutlineRead {
            session_id: "claude-code.alice".into(),
            path: "src/big.rs".into(),
            digest: "a".repeat(64),
            lines: 2400,
            bytes: 96000,
        }
    );
    let Outcome::ReadOutline {
        outline: Some(outline),
        definitions: 2,
        skipped: None,
    } = outcome("read-outline-response-v10.json")
    else {
        panic!("an outline");
    };
    assert_eq!((outline[0].line, outline[0].end_line), (12, 80));
    assert!(outline[0].exported && !outline[1].exported);

    let Outcome::Events { events } = outcome("events-response-v10.json") else {
        panic!("an event page");
    };
    assert!(matches!(
        events[0].event,
        langspan_core::Event::ReadOutlined { .. }
    ));
}

/// The keys of `value`'s objects, at any depth.
fn keys_of(value: &serde_json::Value, into: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, inner) in fields {
                into.insert(key.clone());
                keys_of(inner, into);
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|item| keys_of(item, into)),
        _ => {}
    }
}

/// Keys in the vectors that 0.70.0 does not declare and need not: the IDs,
/// names and reasons that key a map, and any field added since to an object
/// that only answers carry, which it ignores (ADR 0015).
const NOT_DECLARED: [&str; 7] = [
    "app",
    "by-kind-1",
    "claude-code.alice",
    "intent-1",
    "lease-1",
    "refusal-1",
    "stale_base",
];

/// Issue #412: a hook or MCP server of 0.70.0 that is still running reads
/// this build's answers. `fixtures/wire-fields/0.70.0.txt` holds the field
/// names and outcome types that release declares, and
/// `fixtures/event-types/0.70.0.txt` its event types. A name it declares for
/// another type passes: the list catches a new name, not a moved one.
#[test]
fn a_client_of_0_70_0_is_sent_only_field_names_it_declares() {
    let lines = |text: &'static str| text.lines().collect::<BTreeSet<_>>();
    let declared = lines(include_str!("../fixtures/wire-fields/0.70.0.txt"));
    let event_types = lines(include_str!("../fixtures/event-types/0.70.0.txt"));
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let (mut checked, mut unknown) = (0, Vec::new());
    for entry in std::fs::read_dir(fixtures).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let is = |kind: &str| name.contains(&format!("-{kind}-v10"));
        if !is("event") && !is("outcome") && !is("response") {
            continue;
        }
        let value: serde_json::Value = read(&wire(&name));
        let read_by_type = if is("event") {
            event_types.contains(value["type"].as_str().unwrap())
        } else {
            let kind = value["outcome"]["type"].as_str().unwrap();
            declared.contains(format!("outcome:{kind}").as_str())
        };
        if !read_by_type {
            continue;
        }
        checked += 1;
        let mut sent = BTreeSet::new();
        keys_of(&value, &mut sent);
        unknown.extend(
            sent.into_iter()
                .filter(|key| key != "type" && !declared.contains(key.as_str()))
                .filter(|key| !NOT_DECLARED.contains(&key.as_str()))
                .map(|key| format!("{key} in {name}")),
        );
    }
    assert!(checked > 250, "{checked} vectors checked");
    assert!(
        unknown.is_empty(),
        "0.70.0 does not declare {unknown:#?}: it refuses an answer with an unknown field in a \
         stored object; one that only answers carry belongs in NOT_DECLARED"
    );
}

/// Issue #283: two features each add a capability on a line of its own, in
/// name order, and Git merges the two additions without a conflict.
#[test]
fn two_new_capabilities_are_added_on_lines_of_their_own() {
    let source = include_str!("../crates/langspan-core/src/protocol.rs");
    let start = source.find("pub const CAPABILITIES").expect("the table");
    let body: Vec<String> = source[start..]
        .lines()
        .skip(1)
        .take_while(|line| line.trim() != "];")
        .map(str::to_string)
        .collect();
    assert_eq!(body.len(), CAPABILITIES.len(), "one line per capability");
    for (line, name) in body.iter().zip(CAPABILITIES) {
        assert_eq!(line.trim_start(), format!("\"{name}\","));
    }
    let listed = CAPABILITIES.to_vec();
    let mut sorted = listed.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(listed, sorted, "in name order, each once");

    let add = |name: &str| {
        let line = format!("    \"{name}\",");
        let mut lines = body.clone();
        let at = lines
            .iter()
            .position(|held| held.trim_start() > line.trim_start())
            .unwrap_or(lines.len());
        lines.insert(at, line);
        lines.join("\n") + "\n"
    };
    let dir = std::env::temp_dir().join(format!("ls-capabilities-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("base"), body.join("\n") + "\n").unwrap();
    std::fs::write(dir.join("ours"), add("batched_reads")).unwrap();
    std::fs::write(dir.join("theirs"), add("session_tags")).unwrap();
    let merged = std::process::Command::new("git")
        .args(["merge-file", "-p", "ours", "base", "theirs"])
        .current_dir(&dir)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let text = String::from_utf8(merged.stdout).unwrap();
    assert!(merged.status.success(), "a conflict:\n{text}");
    assert!(
        text.contains("\"batched_reads\"") && text.contains("\"session_tags\""),
        "{text}"
    );
}

/// Issue #332: the current client reads a response tolerantly. Every
/// response vector, with a field this build does not know added to the
/// frame and to its outcome, reads as it did without it; so does one
/// added to an object only responses carry. Requests and events stay
/// strict.
#[test]
fn the_client_ignores_response_fields_it_does_not_know() {
    use serde_json::{Value, json};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut read = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !(name.contains("-outcome-v") || name.contains("-response-v")) {
            continue;
        }
        let wire: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let known: Response = serde_json::from_value(wire.clone()).unwrap();
        let mut later = wire;
        later["from_a_later_build"] = json!({"nested": [1]});
        later["outcome"]["from_a_later_build"] = json!(true);
        let response: Response = serde_json::from_value(later).expect(&name);
        assert_eq!(response, known, "{name}");
        read += 1;
    }
    assert!(read > 100, "{read} response vectors");

    let mut briefing: Value =
        serde_json::from_slice(include_bytes!("../fixtures/briefing-outcome-v10.json")).unwrap();
    briefing["outcome"]["briefing"]["later"] = json!(1);
    briefing["outcome"]["briefing"]["peers"][0]["later"] = json!(1);
    briefing["outcome"]["briefing"]["peers"][0]["recent"][0]["later"] = json!(1);
    serde_json::from_value::<Response>(briefing).unwrap();
    let mut changes: Value =
        serde_json::from_slice(include_bytes!("../fixtures/changes-outcome-v10.json")).unwrap();
    changes["outcome"]["scan"]["later"] = json!(1);
    serde_json::from_value::<Response>(changes).unwrap();

    let mut request: Value =
        serde_json::from_slice(include_bytes!("../fixtures/changes-command-v10.json")).unwrap();
    request["command"]["later"] = json!(1);
    assert!(serde_json::from_value::<Request>(request).is_err());
    let event: Value = serde_json::from_slice(include_bytes!(
        "../fixtures/workspace-registered-event-v10.json"
    ))
    .unwrap();
    for at in ["/later", "/workspace/later"] {
        let mut extra = event.clone();
        let (parent, key) = at.rsplit_once('/').unwrap();
        extra.pointer_mut(parent).unwrap()[key] = json!(1);
        assert!(
            serde_json::from_value::<langspan_core::Event>(extra).is_err(),
            "{at}"
        );
    }
}

/// A retried checkout report is the same request when only one of the two
/// says when the command finished on the clock.
#[test]
fn a_checkout_report_is_the_same_request_with_and_without_its_clock_time() {
    let name = "observe-checkout-run-command-v10.json";
    let plain = command(name);
    let report = |finish| {
        let mut request: serde_json::Value = read(&wire(name));
        request["command"]["finished_clock_ms"] = serde_json::json!(finish);
        serde_json::from_value::<Request>(request).unwrap().command
    };
    let anchored = report(50_000);
    assert!(plain.same_request(&anchored));
    assert!(anchored.same_request(&plain));
    assert!(!anchored.same_request(&report(50_001)));
}

/// What a landing, a report, a renamed name's history and a recall tell
/// beyond their first form.
#[test]
fn the_history_report_landing_and_recall_vectors_keep_their_meaning() {
    use langspan_core::AnchorState;
    let Outcome::History { history } = outcome("rename-history-response-v10.json") else {
        panic!("a history");
    };
    assert_eq!(history.entries[0].evidence.as_deref(), Some("same_body"));
    assert_eq!(
        history.entries[1].before_path.as_deref(),
        Some("app/old_users.py")
    );
    let Outcome::Report { report } = outcome("report-response-v10.json") else {
        panic!("a report");
    };
    assert_eq!(report.sessions[0].counts.refusal_outcomes["adapted"], 1);
    let Outcome::Landed { landing } = outcome("landed-response-v10.json") else {
        panic!("a landing");
    };
    assert_eq!(landing.rebased[0].from, "e".repeat(40));
    assert_eq!(landing.adapted, ["f".repeat(40)]);
    let Outcome::Recall { recall } = outcome("recall-response-v10.json") else {
        panic!("a recall");
    };
    let states: Vec<_> = recall.notes.iter().map(|note| note.anchor_state).collect();
    assert_eq!(
        states,
        [None, Some(AnchorState::Current), Some(AnchorState::Changed)]
    );
    assert!(matches!(
        command("remember-request-v10.json"),
        Command::Remember { symbol: Some(name), tags, .. }
            if name == "parse_upload" && tags == ["api"]
    ));
    assert!(matches!(
        command("brief-changes-only-request-v10.json"),
        Command::Brief {
            changes_only: true,
            ..
        }
    ));
}
