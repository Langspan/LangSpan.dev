//! Messages addressed to files (roadmap E4): who is told is decided at each
//! briefing, from the files a session holds, declared, edited or read, for
//! 30 minutes after the send. Pure core tests: no daemon, no process.
#[path = "support/records.rs"]
mod records;

use langspan_core::{
    BRIEF_HORIZON_MS, Command, Event, Outcome, Recipient, State, ToSymbol, apply, decide,
};
use records::Brief;

const MINUTE: u64 = 60_000;

/// Decide and apply at `now_ms`.
fn run_at(state: &mut State, id: &str, now_ms: u64, command: Command) -> Outcome {
    let decision = decide(state, &command, id, now_ms);
    for event in decision.events {
        apply(state, &event).unwrap();
    }
    decision.outcome
}

fn ready() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    run_at(
        &mut state,
        "w",
        10,
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
    );
    for session in ["alice", "bob", "carol"] {
        run_at(
            &mut state,
            &format!("s-{session}"),
            10,
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        );
    }
    state
}

fn work_on(state: &mut State, session: &str, path: &str, now_ms: u64) {
    run_at(
        state,
        &format!("i-{session}-{now_ms}"),
        now_ms,
        Command::IntentSet {
            session_id: session.into(),
            paths: vec![path.into()],
            summary: "working".into(),
        },
    );
}

fn send_to_paths(from: &str, text: &str, to_paths: &[&str]) -> Command {
    Command::SendMessage {
        workspace_id: "work".into(),
        from: Some(from.into()),
        to: None,
        text: text.into(),
        paths: Vec::new(),
        to_paths: to_paths.iter().map(|path| (*path).into()).collect(),
        to_symbol: None,
        remote: false,
        sender_source: None,
        now: false,
    }
}

/// The message texts a delivered briefing carried to `session`.
fn told(state: &mut State, session: &str, id: &str, now_ms: u64) -> Vec<String> {
    let command = Brief {
        max_peers: 4,
        deliver: true,
        ..Brief::default()
    }
    .of(session);
    match run_at(state, id, now_ms, command) {
        Outcome::Briefing { briefing } => briefing
            .messages
            .into_iter()
            .map(|message| message.text)
            .collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_path_message_reaches_the_session_on_that_file_and_not_one_on_another() {
    let mut state = ready();
    work_on(&mut state, "bob", "src/api.rs", 20);
    work_on(&mut state, "carol", "src/db.rs", 20);
    let sent = run_at(
        &mut state,
        "m1",
        30,
        send_to_paths("alice", "api.rs changed shape", &["src/api.rs"]),
    );
    let Outcome::MessageSent { message, .. } = sent else {
        panic!("{sent:?}");
    };
    assert!(matches!(message.to, Recipient::Paths { .. }));
    assert_eq!(told(&mut state, "bob", "b1", 40), ["api.rs changed shape"]);
    assert!(told(&mut state, "carol", "b2", 40).is_empty());
    assert!(
        told(&mut state, "alice", "b3", 40).is_empty(),
        "the sender never receives its own message"
    );
}

#[test]
fn the_send_result_lists_the_sessions_concerned_at_send_time() {
    let mut state = ready();
    work_on(&mut state, "bob", "src/api.rs", 20);
    work_on(&mut state, "carol", "src/db.rs", 20);
    let sent = run_at(
        &mut state,
        "m1",
        30,
        send_to_paths("alice", "api.rs changed shape", &["src/api.rs"]),
    );
    let Outcome::MessageSent { now_concerned, .. } = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(now_concerned, Some(vec!["bob".to_owned()]));
    let nobody = run_at(
        &mut state,
        "m2",
        31,
        send_to_paths("alice", "unused file", &["src/none.rs"]),
    );
    let Outcome::MessageSent { now_concerned, .. } = nobody else {
        panic!("{nobody:?}");
    };
    assert_eq!(now_concerned, Some(Vec::new()));
}

#[test]
fn each_recipient_receives_it_once() {
    let mut state = ready();
    work_on(&mut state, "bob", "src/api.rs", 20);
    run_at(
        &mut state,
        "m1",
        30,
        send_to_paths("alice", "once", &["src/api.rs"]),
    );
    assert_eq!(told(&mut state, "bob", "b1", 40), ["once"]);
    assert!(told(&mut state, "bob", "b2", 50).is_empty());
}

#[test]
fn a_session_that_starts_on_the_file_later_still_receives_it_until_the_horizon() {
    let mut state = ready();
    run_at(
        &mut state,
        "m1",
        MINUTE,
        send_to_paths("alice", "later", &["src/api.rs"]),
    );
    assert!(
        told(&mut state, "bob", "b0", 2 * MINUTE).is_empty(),
        "not concerned yet"
    );
    work_on(&mut state, "bob", "src/api.rs", 6 * MINUTE);
    assert_eq!(told(&mut state, "bob", "b1", 6 * MINUTE + 1), ["later"]);
}

#[test]
fn after_the_horizon_a_session_that_starts_on_the_file_is_not_told() {
    let mut state = ready();
    run_at(
        &mut state,
        "m1",
        MINUTE,
        send_to_paths("alice", "stale", &["src/api.rs"]),
    );
    let late = MINUTE + BRIEF_HORIZON_MS + MINUTE;
    work_on(&mut state, "carol", "src/api.rs", late - 1);
    assert!(told(&mut state, "carol", "b1", late).is_empty());
}

#[test]
fn a_path_message_cannot_also_name_a_session_or_go_to_other_machines() {
    let mut state = ready();
    let mut both = send_to_paths("alice", "x", &["src/api.rs"]);
    if let Command::SendMessage { to, .. } = &mut both {
        *to = Some("bob".into());
    }
    let Outcome::Error { code, .. } = run_at(&mut state, "m1", 30, both) else {
        panic!("--to with --to-path must be refused");
    };
    assert_eq!(code, "invalid_message");
    let mut remote = send_to_paths("alice", "x", &["src/api.rs"]);
    if let Command::SendMessage { remote: flag, .. } = &mut remote {
        *flag = true;
    }
    assert!(matches!(
        run_at(&mut state, "m2", 30, remote),
        Outcome::Error { .. }
    ));
    let nine: Vec<String> = (0..9).map(|i| format!("src/f{i}.rs")).collect();
    let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
    assert!(matches!(
        run_at(&mut state, "m3", 30, send_to_paths("alice", "x", &nine)),
        Outcome::Error { .. }
    ));
}

fn send_to_symbol(files: &[&str]) -> Command {
    let Command::SendMessage {
        workspace_id,
        from,
        text,
        paths,
        ..
    } = send_to_paths("alice", "UploadResponse.id is now upload_id", &[])
    else {
        unreachable!()
    };
    Command::SendMessage {
        workspace_id,
        from,
        to: None,
        text,
        paths,
        to_paths: Vec::new(),
        to_symbol: Some(ToSymbol {
            name: "UploadResponse".into(),
            files: files.iter().map(|file| (*file).into()).collect(),
        }),
        remote: false,
        sender_source: None,
        now: false,
    }
}

#[test]
fn a_message_to_a_name_reaches_a_session_on_a_file_the_index_found_it_in() {
    let mut state = ready();
    work_on(&mut state, "bob", "web/client.ts", 20);
    work_on(&mut state, "carol", "src/db.rs", 20);
    let sent = run_at(
        &mut state,
        "m1",
        30,
        send_to_symbol(&["src/upload.rs", "web/client.ts"]),
    );
    let Outcome::MessageSent { message, .. } = sent else {
        panic!("{sent:?}");
    };
    assert!(
        matches!(&message.to, Recipient::Paths { symbol: Some(name), .. } if name == "UploadResponse")
    );
    assert_eq!(
        told(&mut state, "bob", "b1", 40),
        ["UploadResponse.id is now upload_id"]
    );
    assert!(told(&mut state, "carol", "b2", 40).is_empty());
    assert!(told(&mut state, "bob", "b3", 50).is_empty(), "once");
    // Held for the horizon only.
    work_on(&mut state, "carol", "web/client.ts", 20);
    assert!(told(&mut state, "carol", "b4", 30 + BRIEF_HORIZON_MS + 1).is_empty());
}

#[test]
fn a_message_to_a_name_is_refused_with_a_session_files_or_a_bad_name() {
    let mut state = ready();
    let mut with_session = send_to_symbol(&["src/upload.rs"]);
    if let Command::SendMessage { to, .. } = &mut with_session {
        *to = Some("bob".into());
    }
    let mut with_files = send_to_symbol(&["src/upload.rs"]);
    if let Command::SendMessage { to_paths, .. } = &mut with_files {
        *to_paths = vec!["src/api.rs".into()];
    }
    let mut spaced = send_to_symbol(&["src/upload.rs"]);
    if let Command::SendMessage { to_symbol, .. } = &mut spaced {
        to_symbol.as_mut().unwrap().name = "two words".into();
    }
    let many: Vec<String> = (0..33).map(|i| format!("src/f{i}.rs")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    for (i, command) in [with_session, with_files, spaced, send_to_symbol(&many)]
        .into_iter()
        .enumerate()
    {
        assert!(
            matches!(
                run_at(&mut state, &format!("r{i}"), 30, command),
                Outcome::Error { .. }
            ),
            "case {i}"
        );
    }
}
