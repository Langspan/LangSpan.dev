//! Two hook processes for the same recipient, with the first held at stdout.
use super::*;
use std::{
    io::{ErrorKind, Read},
    os::{fd::OwnedFd, unix::net::UnixStream},
};

#[test]
fn overlapping_prompts_place_a_pending_message_in_one_reply() {
    let f = Fixture::new();
    f.start_session("codex", BOB);
    let session = format!("codex.{BOB}");
    let marker = "the concurrent output marker";
    f.send(&[
        "message",
        "work",
        marker,
        "--to",
        &session,
        "--request-id",
        "overlap",
    ]);

    let (mut reader, mut writer) = UnixStream::pair().unwrap();
    writer.set_nonblocking(true).unwrap();
    let mut padding = 0;
    loop {
        match writer.write(&[0; 4096]) {
            Ok(0) => panic!("socket closed while filling it"),
            Ok(bytes) => padding += bytes,
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) => panic!("cannot fill hook output: {e}"),
        }
    }
    writer.set_nonblocking(false).unwrap();
    reader
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    let prompt = lifecycle("UserPromptSubmit", BOB, &f.root());
    let hook = start_prompt(&f, &prompt, Stdio::from(OwnedFd::from(writer)));
    let db = rusqlite::Connection::open_with_flags(
        f.state_dir().join("state.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let offered: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE json_extract(command_json, '$.op') = 'brief'
             AND json_extract(command_json, '$.deliver') = 1
             AND json_extract(outcome_json, '$.briefing.messages[0].message_id') = 'overlap')",
            [], |r| r.get(0)).unwrap();
        if offered {
            break;
        }
        assert!(
            Instant::now() < until,
            "first hook never received the message"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let second = f.run_with("codex", &prompt, false, &["--budget-ms", "1000"]);
    let legacy = wire(
        &f,
        "older-reader",
        json!({"op":"brief","session_id":session,"max_peers":4,"deliver":true,"mcp":true}),
    );
    let langspan_core::Outcome::Briefing { briefing: older } = legacy.outcome else {
        panic!("{legacy:?}")
    };
    let before_drain = f.status("overlap");
    let mut actual = Vec::new();
    reader.read_to_end(&mut actual).unwrap();
    let first = hook.wait_with_output().unwrap();
    assert!(first.status.success(), "{:?}", first.stderr);
    let text = std::str::from_utf8(&actual[padding..]).unwrap();
    assert!(text.contains(marker), "{text}");
    assert!(
        !mentions(&second, marker),
        "both prompts displayed {marker}"
    );
    assert!(
        older.messages.is_empty(),
        "an older client took messages in an active hook reply"
    );
    assert_eq!(before_drain["state"], "pending");
    assert_eq!(f.status("overlap")["state"], "done");
    assert!(!mentions(&f.prompt("codex", BOB), marker));
}

fn wire(f: &Fixture, id: &str, command: Value) -> langspan::protocol::Response {
    let request = langspan::protocol::Request::new(id, serde_json::from_value(command).unwrap());
    langspan::ipc::client::call(&f.state_dir(), &request).unwrap()
}

#[test]
fn a_lost_coordinator_reply_survives_restart_and_broadcast_reaches_both_readers() {
    let mut f = Fixture::new();
    let bob = format!("codex.{BOB}");
    let alice = format!("codex.{ALICE}");
    f.start_session("codex", BOB);
    f.start_session("codex", ALICE);
    let marker = "broadcast after lost socket";
    f.send(&["message", "work", marker, "--request-id", "restart-msg"]);
    let command =
        json!({"op":"brief","session_id":bob,"max_peers":4,"deliver":true,"confirm_messages":true});
    let offer = langspan::protocol::Request::new(
        "dropped-socket",
        serde_json::from_value(command.clone()).unwrap(),
    );
    let mut stream = UnixStream::connect(f.state_dir().join("daemon.sock")).unwrap();
    stream
        .write_all(&langspan::protocol::encode(&offer).unwrap())
        .unwrap();
    let db = rusqlite::Connection::open_with_flags(
        f.state_dir().join("state.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let saved: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM receipts WHERE request_id='dropped-socket')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        if saved {
            break;
        }
        assert!(
            Instant::now() < until,
            "the daemon never processed the lost reply"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // Drop the processed reply without reading a byte. Closing before the
    // receipt exists would also permit the server to abandon the request.
    drop(stream);
    assert_eq!(f.status("restart-msg")["state"], "pending");
    let rejected = wire(
        &f,
        "wrong-reader",
        json!({"op":"confirm_message_output","session_id":alice,"brief_id":"dropped-socket","message_ids":["restart-msg"]}),
    );
    assert!(matches!(
        rejected.outcome,
        langspan_core::Outcome::Error { .. }
    ));
    let mut daemon = f.child.take().unwrap();
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    f.start();
    for (session, register) in [(&bob, "resume-b"), (&alice, "resume-a")] {
        let registered = wire(
            &f,
            register,
            json!({"op":"session_register","session_id":session,"workspace_id":"work"}),
        );
        assert!(
            !matches!(registered.outcome, langspan_core::Outcome::Error { .. }),
            "{registered:?}"
        );
    }
    assert!(mentions(&f.prompt("codex", BOB), marker));
    assert!(!mentions(&f.prompt("codex", BOB), marker));
    assert!(mentions(&f.prompt("codex", ALICE), marker));
    assert_eq!(f.status("restart-msg")["state"], "done");
    let mut q = db
        .prepare(
            "SELECT json_extract(event_json,'$.session_id'),json_extract(event_json,'$.via')
        FROM events WHERE json_extract(event_json,'$.type')='messages_read'
        AND json_extract(event_json,'$.messages[0]')='restart-msg' ORDER BY seq",
        )
        .unwrap();
    let acks: Vec<(String, String)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(acks, [(bob, "briefing".into()), (alice, "briefing".into())]);
}

#[test]
fn replaying_the_same_numbered_prompt_omits_an_already_written_message() {
    let f = Fixture::new();
    f.start_session("codex", BOB);
    let marker = "one numbered prompt output";
    f.send(&[
        "message",
        "work",
        marker,
        "--to",
        &format!("codex.{BOB}"),
        "--request-id",
        "numbered-message",
    ]);
    let mut prompt = lifecycle("UserPromptSubmit", BOB, &f.root());
    prompt["turn_id"] = json!("same-turn");
    assert!(mentions(&f.run("codex", &prompt), marker));
    assert_eq!(f.status("numbered-message")["state"], "done");
    assert!(!mentions(&f.run("codex", &prompt), marker));
}

#[test]
fn a_confirmation_names_only_placed_messages_and_replays_its_first_result() {
    let f = Fixture::new();
    let session = format!("codex.{BOB}");
    f.start_session("codex", BOB);
    for id in ["first", "second"] {
        f.send(&["message", "work", id, "--to", &session, "--request-id", id]);
    }
    let offered = wire(
        &f,
        "offer-both",
        json!({"op":"brief","session_id":session,"max_peers":4,"deliver":true,"confirm_messages":true}),
    );
    let langspan_core::Outcome::Briefing { briefing } = offered.outcome else {
        panic!("{offered:?}")
    };
    assert_eq!(briefing.messages.len(), 2);
    let confirm = |ids: Value| json!({"op":"confirm_message_output","session_id":session,"brief_id":"offer-both","message_ids":ids});
    let unrelated = wire(&f, "unrelated-id", confirm(json!(["never-offered"])));
    assert!(matches!(
        unrelated.outcome,
        langspan_core::Outcome::Error { .. }
    ));
    let repeated = wire(&f, "unrelated-id", confirm(json!(["never-offered"])));
    assert!(repeated.replayed);
    assert_eq!(repeated.outcome, unrelated.outcome);
    let different = wire(&f, "unrelated-id", confirm(json!(["first"])));
    assert!(
        matches!(different.outcome, langspan_core::Outcome::Error { ref code, .. } if code == "request_id_conflict")
    );
    let placed = confirm(json!(["second"]));
    let first = wire(&f, "placed-one", placed.clone());
    assert!(matches!(
        first.outcome,
        langspan_core::Outcome::MessageOutputConfirmed { confirmed: 1, .. }
    ));
    let again = wire(&f, "placed-one", placed);
    assert!(again.replayed);
    assert_eq!(again.outcome, first.outcome);
    let conflicting = wire(&f, "placed-one", confirm(json!(["first"])));
    assert!(
        matches!(conflicting.outcome, langspan_core::Outcome::Error { ref code, .. } if code == "request_id_conflict")
    );
    assert_eq!(f.status("second")["state"], "done");
    assert_eq!(f.status("first")["state"], "pending");
}

/// The rows a hook leaves: one event and its confirmation's receipt, however
/// many messages it placed, and none when it had nothing to place.
#[test]
fn a_hook_stores_one_event_for_all_it_placed_and_nothing_when_it_placed_none() {
    let f = Fixture::new();
    let session = format!("codex.{BOB}");
    f.start_session("codex", BOB);
    for id in ["one", "two", "three"] {
        f.send(&["message", "work", id, "--request-id", id]);
    }
    let db = rusqlite::Connection::open(f.state_dir().join("state.sqlite3")).unwrap();
    let rows = || -> (i64, i64) {
        let count = "SELECT (SELECT count(*) FROM events), (SELECT count(*) FROM receipts)";
        db.query_row(count, [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
    };
    let brief = |id| {
        let command = json!({"op":"brief","session_id":session,"max_peers":4,"deliver":true,"confirm_messages":true});
        match wire(&f, id, command).outcome {
            langspan_core::Outcome::Briefing { briefing } => briefing.messages.len(),
            other => panic!("{other:?}"),
        }
    };
    let (events, receipts) = rows();
    assert_eq!(brief("offer"), 3);
    let confirm = json!({"op":"confirm_message_output","session_id":session,"brief_id":"offer","message_ids":["one","two","three"]});
    let confirmed = wire(&f, "confirm", confirm.clone());
    assert!(matches!(
        confirmed.outcome,
        langspan_core::Outcome::MessageOutputConfirmed { confirmed: 3, .. }
    ));
    assert_eq!(rows(), (events + 1, receipts + 1));
    assert!(wire(&f, "confirm", confirm).replayed);
    assert_eq!(brief("offer"), 0);
    assert_eq!(brief("nothing-new"), 0);
    assert_eq!(rows(), (events + 1, receipts + 1));
    for id in ["one", "two", "three"] {
        assert_eq!(f.status(id)["recipients"][0]["via"], "briefing");
    }
}

fn start_prompt(f: &Fixture, prompt: &Value, stdout: Stdio) -> Child {
    let mut hook = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["hook", "codex", "--state-dir"])
        .arg(f.state_dir())
        .args(["--workspace", "work", "--root"])
        .arg(f.root())
        .args(["--budget-ms", "4000"])
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(prompt.to_string().as_bytes())
        .unwrap();
    hook
}

fn fail_output(f: &Fixture, prompt: &Value) {
    let read_only = Stdio::from(fs::File::open("/dev/null").unwrap());
    let result = start_prompt(f, prompt, read_only)
        .wait_with_output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let diagnostic = String::from_utf8(result.stderr).unwrap();
    assert!(diagnostic.contains("output_failed"), "{diagnostic}");
}

#[test]
fn a_message_stays_pending_when_the_hook_cannot_write_its_reply() {
    let f = Fixture::new();
    let options = ["--budget-ms", "4000"];
    f.run_with(
        "codex",
        &lifecycle("SessionStart", BOB, &f.root()),
        false,
        &options,
    );
    let recipient = format!("codex.{BOB}");
    let send = |id, text| {
        f.send(&[
            "message",
            "work",
            text,
            "--to",
            &recipient,
            "--request-id",
            id,
        ]);
    };
    let prompt = lifecycle("UserPromptSubmit", BOB, &f.root());
    send("control", "control message");
    let received = f.run_with("codex", &prompt, false, &options);
    assert!(received.context.unwrap().contains("control message"));
    assert_eq!(f.status("control")["state"], "done");

    send("undelivered", "keep the owner message");
    assert_eq!(f.status("undelivered")["state"], "pending");
    fail_output(&f, &prompt);
    let after = f.status("undelivered");
    let retry = f.run_with("codex", &prompt, false, &options);
    assert_eq!(
        after["state"], "pending",
        "{after}; retry: {:?}",
        retry.context
    );
    assert!(retry.context.unwrap().contains("keep the owner message"));
    assert_eq!(f.status("undelivered")["state"], "done");
}

#[test]
fn a_failed_handoff_stays_with_its_first_reader_after_restart() {
    let mut f = Fixture::new();
    f.start_session("codex", ALICE);
    f.start_session("codex", BOB);
    f.start_session("codex", CAROL);
    let sender = format!("codex.{ALICE}");
    let marker = "resume the pending handoff";
    f.send(&["handoff", &sender, marker, "--request-id", "reserved"]);
    fail_output(&f, &lifecycle("UserPromptSubmit", BOB, &f.root()));
    assert_eq!(f.status("reserved")["state"], "pending");
    let mut daemon = f.child.take().unwrap();
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    f.start();
    assert!(!mentions(&f.prompt("codex", CAROL), marker));
    assert_eq!(f.status("reserved")["state"], "pending");
    assert!(mentions(&f.prompt("codex", BOB), marker));
    let done = f.status("reserved");
    assert_eq!(done["state"], "done");
    assert_eq!(
        recipient_statuses(&done),
        [(format!("codex.{BOB}"), "delivered".into())]
    );
}

#[test]
fn a_message_to_everyone_waits_for_a_session_in_another_folder_of_the_repository() {
    let mut f = Fixture::new();
    let folder = f.base.join("folder");
    let git = |arguments: &[&str]| support::git(&f.root(), arguments);
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "one"]);
    git(&["worktree", "add", "--quiet", folder.to_str().unwrap()]);
    let there = |f: &Fixture, name: &str| {
        let mut command = support::hook_command(&f.state_dir(), "codex", "folder", &folder, &[]);
        let output = support::hook_output(&mut command, &lifecycle(name, BOB, &folder));
        String::from_utf8(output.stdout).unwrap()
    };
    f.start_session("claude-code", ALICE);
    there(&f, "SessionStart");
    let alice = format!("claude-code.{ALICE}");
    let limit = Duration::from_secs(30);
    support::wait_until("both folders are one repository", limit, || {
        let (_, status) = f.cli(&["status", "--all", "--json"]);
        status.matches("\"repository_id\"").count() >= 2
    });
    f.send(&[
        "message",
        "work",
        "main has moved",
        "--from",
        &alice,
        "--request-id",
        "m1",
    ]);
    let mut daemon = f.child.take().unwrap();
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    f.start();
    assert_eq!(f.status("m1")["state"], "pending");
    assert!(there(&f, "UserPromptSubmit").contains("main has moved"));
    assert!(!there(&f, "UserPromptSubmit").contains("main has moved"));
    let status = f.status("m1");
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(
        status["recipients"][0]["session_id"],
        format!("codex.{BOB}")
    );
}
