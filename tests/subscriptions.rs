//! Subscriptions over both transports (ADR 0043, "Transport"; issues #628
//! and #653): a session that subscribes is pushed a peer's change as it is
//! committed, in log order, resumes after the last event it has, and is
//! sent a resync when it falls behind. Each test runs a real coordinator
//! and real socket and WebSocket connections: the operating system's
//! sockets, the coordinator's threads and its store are what they verify.
#![cfg(unix)]

#[path = "support/json_schema.rs"]
mod json_schema;
mod support;
#[path = "support/transports.rs"]
mod transports;

/// `frame` meets the subscription frames' schema.
fn meets_schema(frame: &Value) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/protocol/schema");
    if let Err(why) = json_schema::Schemas::at(&dir).check("subscription.schema.json", frame) {
        panic!("{frame} does not meet subscription.schema.json: {why}");
    }
}

use serde_json::{Value, json};
use std::time::{Duration, Instant};
use transports::{BOTH, Client, Coordinator, Transport, config_for, request, subscribe, whole};

/// A coordinator serving `transport`, a workspace `app` with two sessions,
/// and bob's connection subscribed to every key of `src/a.rs`: the
/// `subscribed` frame.
fn subscribed(transport: Transport, after_seq: Option<u64>) -> (Coordinator, Client, Value) {
    let coordinator = Coordinator::start(config_for(transport));
    coordinator.workspace("app", &["src/a.rs", "src/b.rs"]);
    coordinator.session("alice", "app");
    coordinator.session("bob", "app");
    let (client, frame) = subscribe_bob(&coordinator, transport, after_seq);
    (coordinator, client, frame)
}

fn subscribe_bob(
    coordinator: &Coordinator,
    transport: Transport,
    after_seq: Option<u64>,
) -> (Client, Value) {
    let mut client = Client::open(coordinator, transport);
    client.send(&subscribe(
        "s-1",
        "app",
        "bob",
        whole("src/a.rs"),
        after_seq,
    ));
    let frame = client.frame();
    assert_eq!(frame["type"], "subscribed", "{frame}");
    assert_eq!(frame["request_id"], "s-1", "{frame}");
    (client, frame)
}

#[test]
fn a_subscribed_session_is_pushed_a_peers_change_without_polling() {
    for transport in BOTH {
        let (coordinator, mut client, frame) = subscribed(transport, None);
        let start = frame["after_seq"].as_u64().unwrap();
        // Not delivered: another file, and bob's own change.
        coordinator.edit("e-1", "alice", "src/b.rs");
        coordinator.edit("e-2", "bob", "src/a.rs");
        let asked = Instant::now();
        let seq = coordinator.edit("e-3", "alice", "src/a.rs");
        let event = client.frame();
        let waited = asked.elapsed();
        assert_eq!(event["type"], "event", "{transport:?}: {event}");
        assert_eq!(event["seq"], seq, "{transport:?}: {event}");
        assert!(seq > start, "{transport:?}");
        assert_eq!(event["subscriptions"], json!(["s-1"]), "{event}");
        assert_eq!(event["event"]["type"], "lease_granted", "{event}");
        assert_eq!(event["event"]["lease"]["session_id"], "alice", "{event}");
        assert_eq!(
            event["event"]["lease"]["paths"],
            json!(["src/a.rs"]),
            "{event}"
        );
        assert_eq!(event["digest"].as_str().map(str::len), Some(64), "{event}");
        meets_schema(&frame);
        meets_schema(&event);
        // A bound far from the 50 ms target that load cannot shorten.
        assert!(waited < Duration::from_secs(5), "{transport:?}: {waited:?}");
    }
}

#[test]
fn a_subscriber_that_reconnects_after_its_last_seq_receives_what_it_missed_in_order() {
    for transport in BOTH {
        let (coordinator, mut client, _) = subscribed(transport, None);
        let first = coordinator.edit("e-1", "alice", "src/a.rs");
        assert_eq!(client.frame()["seq"], first);
        drop(client);
        let missed = [
            coordinator.edit("e-2", "alice", "src/a.rs"),
            coordinator.edit("e-3", "alice", "src/a.rs"),
        ];
        let (mut client, frame) = subscribe_bob(&coordinator, transport, Some(first));
        assert_eq!(frame["after_seq"], first, "{frame}");
        for seq in missed {
            let event = client.frame();
            assert_eq!(event["seq"], seq, "{transport:?}: {event}");
        }
        let live = coordinator.edit("e-4", "alice", "src/a.rs");
        assert_eq!(client.frame()["seq"], live, "{transport:?}");
    }
}

/// How many lines of `bytes` bytes, each written on its own, a Unix socket
/// takes before a write would wait: what the kernel holds for a client that
/// stops reading. Linux holds several times what macOS does.
fn socket_buffer_frames(bytes: usize) -> usize {
    use std::io::{ErrorKind, Write};
    let (mut writer, _reader) = std::os::unix::net::UnixStream::pair().unwrap();
    writer.set_nonblocking(true).unwrap();
    let mut line = vec![b'x'; bytes.max(1)];
    *line.last_mut().unwrap() = b'\n';
    let mut frames = 0;
    loop {
        match writer.write(&line) {
            Ok(_) => frames += 1,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return frames,
            Err(e) => panic!("measuring the socket buffer: {e}"),
        }
    }
}

/// The client's queue in the coordinator holds 256 frames; the kernel's
/// socket buffer holds some more. Past both, one resync and the close.
#[test]
fn a_subscriber_that_stops_reading_is_sent_one_resync_and_closed() {
    const QUEUE_FRAMES: usize = 256;
    let coordinator = Coordinator::start(json!({"io_timeout_ms": 5000}));
    coordinator.workspace("app", &["src/a.rs"]);
    coordinator.session("alice", "app");
    coordinator.session("bob", "app");
    let (mut client, _) = subscribe_bob(&coordinator, Transport::Socket, None);
    let mut sent = vec![coordinator.edit("e-first", "alice", "src/a.rs")];
    let first = client.frame();
    let mut delivered = vec![first["seq"].as_u64().unwrap()];
    // Enough edits to fill the socket buffer and then the queue, whatever
    // this kernel's buffer holds; a fixed count filled macOS's but not
    // Linux's. The margin covers frames that grow as `seq` gains digits.
    let edits = socket_buffer_frames(first.to_string().len() + 1) + QUEUE_FRAMES + 64;
    for n in 0..edits {
        sent.push(coordinator.edit(&format!("e-{n}"), "alice", "src/a.rs"));
    }
    let resync = loop {
        let frame = client.frame();
        match frame["type"].as_str() {
            Some("event") => delivered.push(frame["seq"].as_u64().unwrap()),
            Some("resync") => break frame,
            _ => panic!("{frame}"),
        }
    };
    assert_eq!(
        client.next(),
        None,
        "the connection closes after the resync"
    );
    assert_eq!(resync["reason"], "queue_full", "{resync}");
    meets_schema(&resync);
    let last = resync["last_seq"].as_u64().unwrap();
    assert!(
        delivered.len() < sent.len(),
        "{} of {}",
        delivered.len(),
        sent.len()
    );
    // Every matching event up to `last_seq` was sent, in order; the rest
    // are read after it.
    let through: Vec<u64> = sent.iter().copied().filter(|seq| *seq <= last).collect();
    assert_eq!(delivered, through);
    assert!(sent.iter().any(|seq| *seq > last));
}

/// The kernel's socket buffer fills well before the queue does; the write
/// that waits on it misses the shortest I/O timeout, and the connection
/// ends with no frame after the events the buffer held.
#[test]
fn a_subscriber_that_stops_reading_past_the_io_timeout_is_closed() {
    let coordinator = Coordinator::start(json!({"io_timeout_ms": 100}));
    coordinator.workspace("app", &["src/a.rs"]);
    coordinator.session("alice", "app");
    coordinator.session("bob", "app");
    let (mut client, _) = subscribe_bob(&coordinator, Transport::Socket, None);
    let mut sent = vec![coordinator.edit("e-first", "alice", "src/a.rs")];
    let first = client.frame();
    let mut delivered = vec![first["seq"].as_u64().unwrap()];
    // Past what this kernel's buffer holds, so a write waits; a fixed 200
    // fitted in Linux's buffer and the connection stayed open. The margin
    // stays far below the 256-frame queue, so no resync comes first.
    let edits = socket_buffer_frames(first.to_string().len() + 1) + 64;
    for n in 0..edits {
        sent.push(coordinator.edit(&format!("e-{n}"), "alice", "src/a.rs"));
    }
    while let Some(frame) = client.next() {
        assert_eq!(frame["type"], "event", "{frame}");
        delivered.push(frame["seq"].as_u64().unwrap());
    }
    assert!(
        delivered.len() < sent.len(),
        "{} of {}",
        delivered.len(),
        sent.len()
    );
    assert_eq!(delivered[..], sent[..delivered.len()]);
}

#[test]
fn refused_subscriptions_say_why_and_leave_the_connection_usable() {
    for transport in BOTH {
        let coordinator = Coordinator::start(config_for(transport));
        coordinator.workspace("app", &["src/a.rs"]);
        let mut client = Client::open(&coordinator, transport);
        let mut without = subscribe("s-1", "app", "bob", whole("src/a.rs"), None);
        without["capabilities"] = json!(["versioned_keys"]);
        let bad_path = subscribe("s-2", "app", "bob", whole("../a.rs"), None);
        let too_deep = {
            let mut frame = subscribe("s-3", "app", "bob", whole("src/a.rs"), None);
            frame["command"]["dependents"] = 3.into();
            frame
        };
        // An event this log never had: the stream cannot start after it.
        let past = subscribe("s-0", "app", "bob", whole("src/a.rs"), Some(1_000_000));
        for (frame, code) in [
            (without, "invalid_subscription"),
            (bad_path, "invalid_path"),
            (too_deep, "invalid_subscription"),
            (past, "invalid_subscription"),
        ] {
            client.send(&frame);
            let reply = client.frame();
            assert_eq!(reply["outcome"]["code"], code, "{transport:?}: {reply}");
            assert_eq!(reply["request_id"], frame["request_id"], "{reply}");
            if frame["request_id"] == "s-0" {
                let message = reply["outcome"]["message"].as_str().unwrap();
                assert!(message.contains("past the newest event"), "{message}");
            }
        }
        client.send(&subscribe("s-4", "app", "bob", whole("src/a.rs"), None));
        assert_eq!(client.frame()["type"], "subscribed");
        // A later subscription starts where the connection is.
        client.send(&subscribe("s-5", "app", "bob", whole("src/a.rs"), Some(0)));
        assert_eq!(client.frame()["outcome"]["code"], "invalid_subscription");
        client.send(&subscribe("s-4", "app", "bob", whole("src/b.rs"), None));
        assert_eq!(client.frame()["outcome"]["code"], "invalid_subscription");
    }
}

#[test]
fn a_held_connection_answers_requests_and_both_transports_answer_alike() {
    let mut answers = Vec::new();
    for transport in BOTH {
        let (coordinator, mut client, frame) = subscribed(transport, None);
        let after = frame["after_seq"].as_u64().unwrap();
        client.send(&request(
            "events-1",
            json!({"op":"events","after":after - 2,"limit":2}),
        ));
        let page = client.frame();
        assert_eq!(page["request_id"], "events-1", "{transport:?}: {page}");
        let direct = coordinator.call(&request(
            "events-1",
            json!({"op":"events","after":after - 2,"limit":2}),
        ));
        assert_eq!(page, direct, "{transport:?}");
        answers.push(page["outcome"]["events"].as_array().unwrap().len());
    }
    assert_eq!(answers, [2, 2]);
}

#[test]
fn a_connection_holds_at_most_64_subscriptions() {
    let coordinator = Coordinator::start(json!({}));
    coordinator.workspace("app", &["src/a.rs"]);
    let mut client = Client::open(&coordinator, Transport::Socket);
    for n in 0..64 {
        client.send(&subscribe(
            &format!("s-{n}"),
            "app",
            "bob",
            whole("src/a.rs"),
            None,
        ));
        assert_eq!(client.frame()["type"], "subscribed", "{n}");
    }
    client.send(&subscribe("s-64", "app", "bob", whole("src/a.rs"), None));
    assert_eq!(client.frame()["outcome"]["code"], "subscriptions_full");
}

#[test]
fn the_coordinator_holds_at_most_64_connections_and_hooks_still_get_answers() {
    let coordinator = Coordinator::start(json!({}));
    coordinator.workspace("app", &["src/a.rs"]);
    let held: Vec<Client> = (0..64)
        .map(|n| {
            let mut client = Client::open(&coordinator, Transport::Socket);
            client.send(&subscribe(
                &format!("s-{n}"),
                "app",
                "bob",
                whole("src/a.rs"),
                None,
            ));
            assert_eq!(client.frame()["type"], "subscribed", "{n}");
            client
        })
        .collect();
    let mut refused = Client::open(&coordinator, Transport::Socket);
    refused.send(&subscribe("s-65", "app", "bob", whole("src/a.rs"), None));
    assert_eq!(refused.frame()["outcome"]["code"], "subscriptions_full");
    let status = coordinator.call(&request("status-1", json!({"op":"status"})));
    assert_eq!(status["outcome"]["type"], "status", "{status}");
    drop(held);
}

/// The source index is built by the coordinator's own scans of a real
/// checkout, so the test waits for it to name the caller.
#[test]
fn a_file_that_depends_on_a_subscribed_key_is_watched_whole() {
    let coordinator = Coordinator::start(json!({}));
    coordinator.workspace_of(
        "app",
        &[
            ("src/api.rs", "pub fn upload() {}\n"),
            ("src/caller.rs", "pub fn run() { upload(); }\n"),
        ],
    );
    coordinator.session("alice", "app");
    let upload = json!([{"key":{"type":"symbol","path":"src/api.rs","symbol":["upload"]}}]);
    let mut request = subscribe("s-1", "app", "bob", upload, None);
    request["command"]["dependents"] = 1.into();
    let mut held = None;
    support::wait_until(
        "the source index to name src/caller.rs as a dependent",
        Duration::from_secs(60),
        || {
            let mut client = Client::open(&coordinator, Transport::Socket);
            client.send(&request);
            let frame = client.frame();
            assert_eq!(frame["type"], "subscribed", "{frame}");
            let found = frame["dependents"] == json!(["src/caller.rs"]);
            if found {
                meets_schema(&frame);
                held = Some(client);
            }
            found
        },
    );
    let mut client = held.unwrap();
    let seq = coordinator.edit("e-1", "alice", "src/caller.rs");
    assert_eq!(client.frame()["seq"], seq);
}

/// bob's subscription to `src/a.rs`, naming `intent_frames` when `with`.
fn subscribe_intents(
    coordinator: &Coordinator,
    transport: Transport,
    with: bool,
    after_seq: Option<u64>,
) -> Client {
    let mut client = Client::open(coordinator, transport);
    let mut asked = subscribe("s-1", "app", "bob", whole("src/a.rs"), after_seq);
    if with {
        asked["capabilities"]
            .as_array_mut()
            .unwrap()
            .push("intent_frames".into());
    }
    client.send(&asked);
    assert_eq!(client.frame()["type"], "subscribed");
    client
}

fn plan(coordinator: &Coordinator, id: &str, session: &str, op: &str, path: &str) {
    let command = match op {
        "intent_set" => json!({"op":op,"session_id":session,"paths":[path],"summary":"plan"}),
        _ => json!({"op":op,"session_id":session}),
    };
    let reply = coordinator.call(&request(id, command));
    assert!(reply["outcome"]["type"].is_string(), "{reply}");
}

/// Intent frames reach only a subscriber that names `intent_frames` and
/// watches a file of the intent; the socket and the held connection are
/// what this verifies. Selection itself is tested in the core.
#[test]
fn an_intent_set_and_ended_is_pushed_to_a_subscriber_of_its_file_that_names_the_capability() {
    for transport in BOTH {
        let (coordinator, _plain, _) = subscribed(transport, None);
        let mut client = subscribe_intents(&coordinator, transport, true, None);
        // Another file's intent, and the subscriber's own, are not sent.
        plan(&coordinator, "i-1", "alice", "intent_set", "src/b.rs");
        plan(&coordinator, "i-2", "alice", "intent_end", "");
        plan(&coordinator, "i-3", "alice", "intent_set", "src/a.rs");
        let set = client.frame();
        assert_eq!(set["type"], "event", "{transport:?}: {set}");
        assert_eq!(set["event"]["type"], "intent_set", "{set}");
        assert_eq!(
            set["event"]["intent"]["paths"],
            json!(["src/a.rs"]),
            "{set}"
        );
        assert_eq!(set["event"]["intent"]["summary"], "plan", "{set}");
        meets_schema(&set);
        plan(&coordinator, "i-4", "alice", "intent_end", "");
        let ended = client.frame();
        assert_eq!(ended["event"]["type"], "intent_ended", "{ended}");
        assert_eq!(ended["event"]["session_id"], "alice", "{ended}");
        meets_schema(&ended);
        // After seq: a resubscription replays what it missed.
        let seq = set["seq"].as_u64().unwrap() - 1;
        drop(client);
        let mut again = subscribe_intents(&coordinator, transport, true, Some(seq));
        assert_eq!(
            again.frame()["event"]["type"],
            "intent_set",
            "{transport:?}"
        );
        assert_eq!(
            again.frame()["event"]["type"],
            "intent_ended",
            "{transport:?}"
        );
    }
}

#[test]
fn a_subscriber_without_the_capability_gets_no_intent_frame() {
    for transport in BOTH {
        let (coordinator, mut client, _) = subscribed(transport, None);
        plan(&coordinator, "i-1", "alice", "intent_set", "src/a.rs");
        plan(&coordinator, "i-2", "alice", "intent_end", "");
        let seq = coordinator.edit("e-1", "alice", "src/a.rs");
        let next = client.frame();
        assert_eq!(
            next["seq"], seq,
            "{transport:?}: first frame after the intent: {next}"
        );
    }
}

/// `frame`'s digest recomputed from its `prev_digest` and `stored` JSON,
/// which is the event it carries.
fn checks_its_link(frame: &Value) -> &str {
    let digest = frame["digest"].as_str().unwrap();
    let (prev, stored) = (
        frame["prev_digest"].as_str().unwrap(),
        frame["stored"].as_str().unwrap(),
    );
    assert_eq!(
        langspan::store::chain::link(prev, stored),
        digest,
        "{frame}"
    );
    let event: Value = serde_json::from_str(stored).unwrap();
    assert_eq!(event, frame["event"], "{frame}");
    digest
}

/// ADR 0043, "The audit log": a stream that names `chained_events` is sent
/// each event's `prev_digest` and `stored` JSON beside its `digest`, so a
/// client checks each event's place in the chain. Between two frames of its
/// filtered stream, a page naming `opaque_events` too leaves nothing out, and
/// its links run from the first frame's digest to the second's.
#[test]
fn an_event_frame_carries_its_link_and_a_page_spans_the_gap_between_two() {
    for transport in BOTH {
        let (coordinator, mut plain, _) = subscribed(transport, None);
        let mut client = Client::open(&coordinator, transport);
        let mut asked = subscribe("s-2", "app", "bob", whole("src/a.rs"), None);
        asked["capabilities"] = json!(["subscriptions", "versioned_keys", "chained_events"]);
        client.send(&asked);
        assert_eq!(client.frame()["type"], "subscribed");
        coordinator.edit("e-1", "alice", "src/a.rs");
        coordinator.edit("e-2", "alice", "src/b.rs");
        coordinator.edit("e-3", "alice", "src/a.rs");
        let (first, second) = (client.frame(), client.frame());
        meets_schema(&first);
        let mut head = checks_its_link(&first).to_owned();
        let end = checks_its_link(&second);
        let mut page = request(
            "page",
            json!({"op":"events","after":first["seq"],"limit":1000}),
        );
        page["capabilities"] = json!(["chained_events", "opaque_events"]);
        let page = coordinator.call(&page);
        let mut reached = false;
        for entry in page["outcome"]["events"].as_array().unwrap() {
            assert_eq!(entry["prev_digest"], head.as_str(), "{entry}");
            head = checks_its_link(entry).to_owned();
            if entry["seq"] == second["seq"] {
                reached = true;
                break;
            }
        }
        assert!(reached, "{transport:?}: {page}");
        assert_eq!(head, end, "{transport:?}");
        let without = plain.frame();
        assert_eq!(without["digest"], first["digest"], "{transport:?}");
        assert!(without.get("stored").is_none(), "{without}");
        assert!(without.get("prev_digest").is_none(), "{without}");
    }
}
