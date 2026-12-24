//! Messages addressed to files (roadmap E4): who is told is decided at each
//! briefing, from the files a session holds, declared, edited or read, until
//! the sender ends. Pure core tests: no daemon, no process.
use crate::records;

use langspan_core::{BRIEF_HORIZON_MS, Command, Outcome, Recipient, State};
use records::{Brief, SendMessage};

const MINUTE: u64 = 60_000;

/// Decide and apply at `now_ms`.
fn run_at(state: &mut State, id: &str, now_ms: u64, command: Command) -> Outcome {
    records::run(state, id, command, now_ms)
}

fn ready() -> State {
    records::ready_with("work", "/repos/work", &["alice", "bob", "carol"])
}

fn work_on(state: &mut State, session: &str, path: &str, now_ms: u64) {
    run_at(
        state,
        &format!("i-{session}-{now_ms}"),
        now_ms,
        Command::IntentSet {
            ttl_ms: None,
            session_id: session.into(),
            paths: vec![path.into()],
            summary: "working".into(),
        },
    );
}

fn send_to_paths(from: &str, text: &str, to_paths: &[&str]) -> Command {
    SendMessage {
        from: Some(from.into()),
        to_paths: to_paths.iter().map(|path| (*path).into()).collect(),
        ..SendMessage::default()
    }
    .of("work", text)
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
fn a_session_that_starts_on_the_file_hours_later_still_receives_it() {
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
    let late = MINUTE + 4 * BRIEF_HORIZON_MS;
    work_on(&mut state, "bob", "src/api.rs", late);
    assert_eq!(told(&mut state, "bob", "b1", late + 1), ["later"]);
}

#[test]
fn a_message_to_files_ends_with_its_sender_or_with_the_owners_half_hour() {
    let mut state = ready();
    let late = MINUTE + BRIEF_HORIZON_MS + MINUTE;
    work_on(&mut state, "carol", "src/api.rs", late - 1);
    let of_alice = send_to_paths("alice", "of alice", &["src/api.rs"]);
    run_at(&mut state, "m1", MINUTE, of_alice);
    let mut of_the_owner = send_to_paths("alice", "of the owner", &["src/api.rs"]);
    if let Command::SendMessage { from, .. } = &mut of_the_owner {
        *from = None;
    }
    run_at(&mut state, "m2", MINUTE, of_the_owner);
    let mut ended = state.clone();
    assert_eq!(told(&mut state, "carol", "b1", late), ["of alice"]);
    let end = Command::SessionEnd {
        session_id: "alice".into(),
    };
    run_at(&mut ended, "end", late, end);
    assert!(told(&mut ended, "carol", "b1", late).is_empty());
}

#[test]
fn a_path_message_cannot_also_name_a_session() {
    let mut state = ready();
    let mut both = send_to_paths("alice", "x", &["src/api.rs"]);
    if let Command::SendMessage { to, .. } = &mut both {
        *to = Some("bob".into());
    }
    let Outcome::Error { code, .. } = run_at(&mut state, "m1", 30, both) else {
        panic!("--to with --to-path must be refused");
    };
    assert_eq!(code, "invalid_message");
    let nine: Vec<String> = (0..9).map(|i| format!("src/f{i}.rs")).collect();
    let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
    assert!(matches!(
        run_at(&mut state, "m3", 30, send_to_paths("alice", "x", &nine)),
        Outcome::Error { .. }
    ));
}

/// The name an earlier build addressed a message to, beside its files.
#[test]
fn a_stored_name_beside_the_files_is_read_past_and_not_kept() {
    let kept = r#"{"kind":"paths","paths":["a.rs"],"at_ms":1,"generation":1}"#;
    let stored = kept.replace("}", r#","symbol":"send"}"#);
    let read: Recipient = serde_json::from_str(&stored).unwrap();
    assert_eq!(serde_json::to_string(&read).unwrap(), kept);
    let unknown = kept.replace("}", r#","other":"send"}"#);
    assert!(serde_json::from_str::<Recipient>(&unknown).is_err());
}
