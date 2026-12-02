//! Messages to sessions on other machines (ADR 0041, issue #65): the
//! opt-in, the send checks, what the publication carries and for how long,
//! and delivery into the receiving sessions' briefings. In process, against
//! the pure core.
#[path = "support/records.rs"]
mod records;

use langspan_core::{
    Briefing, Command, Event, Outcome, Publication, REMOTE_MESSAGE_MS, RemoteMessage, State, apply,
    decide, messages_bytes,
};
use records::Brief;

const ME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const THEM: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ALICE: &str = "claude-code.alice-session";
const CAROL: &str = "codex.carol-session";

fn run(state: &mut State, log: &mut Vec<Event>, id: &str, command: Command, now: u64) -> Outcome {
    let before = state.clone();
    let decision = decide(state, &command, id, now);
    assert_eq!(*state, before, "decisions stay pure");
    for event in decision.events {
        apply(state, &event).unwrap();
        log.push(event);
    }
    decision.outcome
}

fn ok(outcome: Outcome) -> Outcome {
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    outcome
}

fn code(outcome: Outcome) -> String {
    match outcome {
        Outcome::Error { code, .. } => code,
        other => panic!("expected an error: {other:?}"),
    }
}

fn enable(share_messages: bool) -> Command {
    Command::RemoteEnable {
        workspace_id: "work".into(),
        remote: "origin".into(),
        participant: ME.into(),
        name: "Alice".into(),
        share_task: false,
        publish_as_branch: false,
        share_messages,
    }
}

/// A workspace with two sessions; publication enabled when `link` is set.
fn ready(link: Option<bool>) -> (State, Vec<Event>) {
    let mut state = State::default();
    let mut log = vec![Event::Booted { generation: 1 }];
    apply(&mut state, &log[0]).unwrap();
    ok(run(
        &mut state,
        &mut log,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
        0,
    ));
    for session in [ALICE, CAROL] {
        register(&mut state, &mut log, session);
    }
    if let Some(share) = link {
        ok(run(&mut state, &mut log, "enable", enable(share), 0));
    }
    (state, log)
}

fn register(state: &mut State, log: &mut Vec<Event>, session: &str) {
    ok(run(
        state,
        log,
        &format!("s-{session}-{}", state.generation()),
        Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
        0,
    ));
}

fn send(text: &str, paths: &[&str], remote: bool) -> Command {
    send_as(ALICE, None, text, paths, remote)
}

fn send_as(from: &str, to: Option<&str>, text: &str, paths: &[&str], remote: bool) -> Command {
    Command::SendMessage {
        workspace_id: "work".into(),
        from: Some(from.into()),
        to: to.map(str::to_owned),
        text: text.into(),
        paths: paths.iter().map(|path| (*path).into()).collect(),
        to_paths: Vec::new(),
        to_symbol: None,
        remote,
        sender_source: None,
        now: false,
    }
}

fn outbox(state: &mut State, log: &mut Vec<Event>, now: u64) -> Publication {
    match ok(run(
        state,
        log,
        "read",
        Command::RemoteOutbox {
            workspace_id: "work".into(),
        },
        now,
    )) {
        Outcome::RemoteOutbox { publication, .. } => publication,
        other => panic!("{other:?}"),
    }
}

fn brief(
    state: &mut State,
    log: &mut Vec<Event>,
    session: &str,
    id: &str,
    remote: bool,
) -> Briefing {
    match ok(run(
        state,
        log,
        id,
        Brief {
            max_peers: 8,
            deliver: true,
            remote_messages: remote,
            ..Brief::default()
        }
        .of(session),
        1_000,
    )) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    }
}

fn message(id: &str, text: &str) -> RemoteMessage {
    records::RemoteMessage {
        from: Some("codex.0b0b0b0b".into()),
        paths: vec!["src/api/upload.rs".into()],
        ..records::RemoteMessage::default()
    }
    .of(id, text)
}

fn theirs(sequence: u64, messages: Vec<RemoteMessage>) -> Publication {
    records::Publication {
        messages,
        ..records::Publication::default()
    }
    .of(THEM, "Bob", sequence)
}

fn receive(state: &mut State, log: &mut Vec<Event>, id: &str, publication: Publication) -> Outcome {
    run(
        state,
        log,
        id,
        Command::ObserveRemote {
            workspace_id: "work".into(),
            publication,
        },
        500,
    )
}

fn texts(briefing: &Briefing) -> Vec<String> {
    briefing
        .remote_messages
        .iter()
        .map(|view| view.message.text.clone())
        .collect()
}

#[test]
fn a_remote_send_is_refused_until_the_owner_shares_messages_and_adds_nothing() {
    let (mut state, mut log) = ready(None);
    let before = log.len();
    let refused = run(&mut state, &mut log, "m1", send("Hold off", &[], true), 10);
    assert_eq!(code(refused), "remote_not_enabled");
    ok(run(&mut state, &mut log, "enable", enable(false), 10));
    let refused = run(&mut state, &mut log, "m1", send("Hold off", &[], true), 10);
    let Outcome::Error { code, message } = refused else {
        panic!()
    };
    assert_eq!(code, "remote_messages_off");
    assert!(message.contains("--share-messages on"), "{message}");
    assert_eq!(log.len(), before + 1, "only the enable was recorded");
    assert!(outbox(&mut state, &mut log, 10).messages.is_empty());
    // Without `remote`, the message stays local as before.
    ok(run(
        &mut state,
        &mut log,
        "m2",
        send("Local", &[], false),
        10,
    ));
    assert!(outbox(&mut state, &mut log, 10).messages.is_empty());
}

#[test]
fn each_enable_restates_the_choice_and_without_it_sharing_is_off() {
    let (mut state, mut log) = ready(Some(true));
    ok(run(
        &mut state,
        &mut log,
        "m1",
        send("Hold off", &[], true),
        10,
    ));
    assert_eq!(outbox(&mut state, &mut log, 20).messages.len(), 1);
    ok(run(&mut state, &mut log, "again", enable(false), 30));
    assert!(outbox(&mut state, &mut log, 40).messages.is_empty());
    let refused = run(&mut state, &mut log, "m2", send("Again", &[], true), 50);
    assert_eq!(code(refused), "remote_messages_off");
}

#[test]
fn a_shared_message_is_published_for_thirty_minutes_and_delivered_locally_too() {
    let (mut state, mut log) = ready(Some(true));
    let sent = ok(run(
        &mut state,
        &mut log,
        "m-20",
        send(
            "Changing the upload API in the next hour.",
            &["src/api/upload.rs"],
            true,
        ),
        1_000,
    ));
    assert!(matches!(sent, Outcome::MessageSent { message, .. } if message.remote));
    let publication = outbox(&mut state, &mut log, 1_000);
    assert_eq!(
        publication.messages,
        vec![
            records::RemoteMessage {
                from: Some("claude-code.alice-se".into()),
                paths: vec!["src/api/upload.rs".into()],
                ..records::RemoteMessage::default()
            }
            .of("m-20", "Changing the upload API in the next hour.")
        ]
    );
    // Still there just inside the window, gone just past it.
    let last = 1_000 + REMOTE_MESSAGE_MS - 1;
    assert_eq!(outbox(&mut state, &mut log, last).messages.len(), 1);
    assert!(outbox(&mut state, &mut log, last + 1).messages.is_empty());
    // The local session is told as for any message.
    let carol = brief(&mut state, &mut log, CAROL, "b", true);
    assert_eq!(carol.messages.len(), 1);
}

#[test]
fn a_redacted_secret_is_refused_and_a_message_to_one_session_cannot_go_remote() {
    let (mut state, mut log) = ready(Some(true));
    let refused = run(
        &mut state,
        &mut log,
        "m1",
        send("token [redacted] for staging", &[], true),
        10,
    );
    assert_eq!(code(refused), "message_secret_shape");
    let refused = run(
        &mut state,
        &mut log,
        "m2",
        send_as(ALICE, Some(CAROL), "Just you", &[], true),
        10,
    );
    assert_eq!(code(refused), "invalid_message");
    assert!(outbox(&mut state, &mut log, 10).messages.is_empty());
    // The same request ID works once the cause is fixed.
    ok(run(
        &mut state,
        &mut log,
        "m1",
        send("Clean now", &[], true),
        20,
    ));
}

#[test]
fn a_retraction_frees_no_slot_and_the_quota_survives_a_restart() {
    let (mut state, mut log) = ready(Some(true));
    for n in 0..8 {
        ok(run(
            &mut state,
            &mut log,
            &format!("m{n}"),
            send("Hold off", &[], true),
            100 + n,
        ));
    }
    ok(run(
        &mut state,
        &mut log,
        "r",
        Command::RetractMessage {
            workspace_id: "work".into(),
            from: Some(ALICE.into()),
            message_id: Some("m7".into()),
        },
        200,
    ));
    assert_eq!(
        outbox(&mut state, &mut log, 200).messages.len(),
        7,
        "it left"
    );
    let refused = run(&mut state, &mut log, "m8", send("Ninth", &[], true), 300);
    let Outcome::Error {
        code: refusal,
        message,
    } = refused
    else {
        panic!()
    };
    assert_eq!(refusal, "remote_messages_quota");
    assert!(message.contains("in 30 minutes"), "{message}");
    // A restart replays the log: the window still holds all eight.
    let mut replayed = State::default();
    for event in &log {
        apply(&mut replayed, event).unwrap();
    }
    apply(&mut replayed, &Event::Booted { generation: 2 }).unwrap();
    let refused = run(&mut replayed, &mut log, "m8", send("Ninth", &[], true), 400);
    assert_eq!(code(refused), "remote_messages_quota");
    // Once the first leaves the window, one more may go.
    ok(run(
        &mut replayed,
        &mut log,
        "m8",
        send("Ninth", &[], true),
        100 + REMOTE_MESSAGE_MS,
    ));
}

/// The events a daemon commits as a generation starts: its clock read
/// against the wall clock (`Store::open`).
fn boot(state: &mut State, generation: u64, clock_ms: u64, wall_ms: u64) {
    apply(state, &Event::Booted { generation }).unwrap();
    let anchor = langspan_core::ClockAnchor {
        generation,
        clock_ms,
        wall_ms,
    };
    apply(state, &Event::ClockAnchored { anchor }).unwrap();
}

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const HOUR_MS: u64 = 60 * 60 * 1000;

#[test]
fn a_message_from_before_a_reboot_never_comes_back_and_a_daemon_restart_keeps_it() {
    // Sent an hour after the machine started, on its uptime clock.
    let sent = |state: &mut State, log: &mut Vec<Event>| {
        for n in 0..8 {
            ok(run(
                state,
                log,
                &format!("m{n}"),
                send("Hold off", &[], true),
                HOUR_MS,
            ));
        }
    };
    let (mut state, mut log) = ready(Some(true));
    let anchor = langspan_core::ClockAnchor {
        generation: 1,
        clock_ms: 0,
        wall_ms: 10 * DAY_MS,
    };
    apply(&mut state, &Event::ClockAnchored { anchor }).unwrap();
    sent(&mut state, &mut log);
    let before = state.clone();

    // A reboot a day later: the uptime clock starts again, and reaches the
    // old send time an hour on. Nothing sent before it is published, nor
    // counted against the quota.
    boot(&mut state, 2, 10 * 60 * 1000, 11 * DAY_MS);
    register(&mut state, &mut log, ALICE);
    for now in [10 * 60 * 1000, HOUR_MS, HOUR_MS + 60_000] {
        assert!(
            outbox(&mut state, &mut log, now).messages.is_empty(),
            "{now}"
        );
    }
    ok(run(
        &mut state,
        &mut log,
        "after",
        send("New boot", &[], true),
        HOUR_MS + 60_000,
    ));
    assert_eq!(
        outbox(&mut state, &mut log, HOUR_MS + 60_000)
            .messages
            .len(),
        1
    );

    // A daemon restart 10 minutes after the sends, on the same boot: the
    // clock runs on, and the messages stay for the rest of their window.
    let mut state = before.clone();
    let ten = 10 * 60 * 1000;
    boot(&mut state, 2, HOUR_MS + ten, 10 * DAY_MS + HOUR_MS + ten);
    register(&mut state, &mut log, ALICE);
    assert_eq!(
        outbox(&mut state, &mut log, HOUR_MS + ten).messages.len(),
        8
    );
    let refused = run(
        &mut state,
        &mut log,
        "m8",
        send("Ninth", &[], true),
        HOUR_MS + ten,
    );
    assert_eq!(code(refused), "remote_messages_quota");
    let last = HOUR_MS + REMOTE_MESSAGE_MS - 1;
    assert_eq!(outbox(&mut state, &mut log, last).messages.len(), 8);
    assert!(outbox(&mut state, &mut log, last + 1).messages.is_empty());

    // Restarted on the same boot after the window ended, by the wall clock:
    // gone, though the uptime clock alone could not tell.
    let mut state = before;
    boot(
        &mut state,
        2,
        HOUR_MS + ten,
        10 * DAY_MS + HOUR_MS + REMOTE_MESSAGE_MS,
    );
    register(&mut state, &mut log, ALICE);
    assert!(
        outbox(&mut state, &mut log, HOUR_MS + ten)
            .messages
            .is_empty()
    );
}

#[test]
fn messages_past_six_kibibytes_are_refused() {
    let (mut state, mut log) = ready(Some(true));
    let long: Vec<String> = (0..8)
        .map(|n| format!("src/{n}/{}.rs", "x".repeat(180)))
        .collect();
    let paths: Vec<&str> = long.iter().map(String::as_str).collect();
    let text = "t".repeat(400);
    let mut refused = None;
    for n in 0..8 {
        if let Outcome::Error { code, message } = run(
            &mut state,
            &mut log,
            &format!("m{n}"),
            send(&text, &paths, true),
            10,
        ) {
            refused = Some((n, code, message));
            break;
        }
    }
    let (n, code, message) = refused.expect("a send past 6 KiB is refused");
    assert_eq!(code, "remote_messages_full");
    assert!(message.contains("in 30 minutes"), "{message}");
    let published = outbox(&mut state, &mut log, 10).messages;
    assert_eq!(published.len(), n);
    assert!(messages_bytes(&published) <= 6 * 1024);
}

#[test]
fn the_size_of_messages_is_what_serde_json_writes() {
    let mut odd = message("m-1", "quote \" back \\ tab\u{7f} é");
    odd.to = Some(THEM.into());
    let mut owner = message("m-2", "plain");
    owner.from = None;
    owner.paths.clear();
    for messages in [vec![], vec![odd.clone()], vec![odd, owner]] {
        assert_eq!(
            messages_bytes(&messages),
            serde_json::to_vec(&messages).unwrap().len(),
            "{messages:?}"
        );
    }
}

#[test]
fn a_teammates_message_reaches_each_session_once_and_a_replay_delivers_nothing() {
    let (mut state, mut log) = ready(Some(true));
    ok(receive(
        &mut state,
        &mut log,
        "o1",
        theirs(1, vec![message("m-20", "Changing the upload API.")]),
    ));
    // A client that does not show them is never given them.
    assert!(
        brief(&mut state, &mut log, ALICE, "b0", false)
            .remote_messages
            .is_empty()
    );
    let alice = brief(&mut state, &mut log, ALICE, "b1", true);
    assert_eq!(texts(&alice), ["Changing the upload API."]);
    assert_eq!(alice.remote_messages[0].name, "Bob");
    assert_eq!(alice.remote_messages[0].participant, THEM);
    assert!(log.iter().any(|event| matches!(
        event,
        Event::RemoteMessageDelivered { session_id, message_id, text, .. }
            if session_id == ALICE && message_id == "m-20" && text == "Changing the upload API."
    )));
    assert!(
        brief(&mut state, &mut log, ALICE, "b2", true)
            .remote_messages
            .is_empty()
    );
    // Telling one session leaves it due for the other.
    assert_eq!(
        texts(&brief(&mut state, &mut log, CAROL, "b3", true)).len(),
        1
    );
    // The same or an older publication again delivers nothing twice.
    receive(
        &mut state,
        &mut log,
        "o2",
        theirs(1, vec![message("m-20", "Changing the upload API.")]),
    );
    receive(
        &mut state,
        &mut log,
        "o3",
        theirs(2, vec![message("m-20", "Changing the upload API.")]),
    );
    assert!(
        brief(&mut state, &mut log, ALICE, "b4", true)
            .remote_messages
            .is_empty()
    );
    // A restart rebuilds the delivered set from the log.
    let mut replayed = State::default();
    for event in &log {
        apply(&mut replayed, event).unwrap();
    }
    apply(&mut replayed, &Event::Booted { generation: 2 }).unwrap();
    register(&mut replayed, &mut log, ALICE);
    register(&mut replayed, &mut log, "claude-code.dave-session");
    ok(receive(
        &mut replayed,
        &mut log,
        "o4",
        theirs(3, vec![message("m-20", "Changing the upload API.")]),
    ));
    assert!(
        brief(&mut replayed, &mut log, ALICE, "b5", true)
            .remote_messages
            .is_empty()
    );
    // A session that registers while it is still held receives it.
    let dave = brief(
        &mut replayed,
        &mut log,
        "claude-code.dave-session",
        "b6",
        true,
    );
    assert_eq!(texts(&dave).len(), 1);
}

#[test]
fn at_most_two_remote_messages_per_briefing_and_local_ones_are_not_pushed_out() {
    let (mut state, mut log) = ready(Some(true));
    let mut elsewhere = message("m-x", "For another machine");
    elsewhere.to = Some("cccccccccccccccccccccccccccccccc".into());
    let mut mine = message("m-me", "For this machine");
    mine.to = Some(ME.into());
    ok(receive(
        &mut state,
        &mut log,
        "o1",
        theirs(
            1,
            vec![
                elsewhere,
                mine,
                message("m-1", "one"),
                message("m-2", "two"),
            ],
        ),
    ));
    for n in 0..3 {
        ok(run(
            &mut state,
            &mut log,
            &format!("local-{n}"),
            send_as(CAROL, None, &format!("local {n}"), &[], false),
            10,
        ));
    }
    let first = brief(&mut state, &mut log, ALICE, "b1", true);
    assert_eq!(first.messages.len(), 3, "every local message");
    assert_eq!(texts(&first).len(), 1, "four in all");
    let second = brief(&mut state, &mut log, ALICE, "b2", true);
    assert_eq!(texts(&second).len(), 2, "at most two remote");
    let third = brief(&mut state, &mut log, ALICE, "b3", true);
    let mut all = [texts(&first), texts(&second), texts(&third)].concat();
    all.sort();
    assert_eq!(
        all,
        ["For this machine", "one", "two"],
        "never the other machine's"
    );
}

#[test]
fn a_publication_with_an_invalid_message_is_rejected_whole() {
    let (mut state, mut log) = ready(Some(true));
    for bad in [
        message("m-1", "line\nbreak"),
        message("m-1", &"x".repeat(401)),
        RemoteMessage {
            to: Some("not-a-participant".into()),
            ..message("m-1", "ok")
        },
        RemoteMessage {
            paths: vec!["../outside".into()],
            ..message("m-1", "ok")
        },
    ] {
        let outcome = receive(&mut state, &mut log, "o", theirs(1, vec![bad.clone()]));
        assert!(matches!(outcome, Outcome::Error { .. }), "{bad:?}");
    }
    let nine = (0..9).map(|n| message(&format!("m-{n}"), "x")).collect();
    assert!(matches!(
        receive(&mut state, &mut log, "o", theirs(1, nine)),
        Outcome::Error { .. }
    ));
}

const ERIN: &str = "claude-code.erin-session";

/// `ready(Some(true))` plus a linked worktree "tree" of the same repository,
/// with ERIN's session in it.
fn with_worktree() -> (State, Vec<Event>) {
    let (mut state, mut log) = ready(Some(true));
    let commands = [
        Command::WorkspaceRegister {
            workspace_id: "tree".into(),
            root: "/repos/work-tree".into(),
        },
        Command::ObserveWorkspaceGit {
            workspace_id: "work".into(),
            repository_id: "repo".into(),
            branch_ref: Some("refs/heads/main".into()),
        },
        Command::ObserveWorkspaceGit {
            workspace_id: "tree".into(),
            repository_id: "repo".into(),
            branch_ref: Some("refs/heads/feature".into()),
        },
        Command::SessionRegister {
            session_id: ERIN.into(),
            workspace_id: "tree".into(),
            parent: None,
            headless: false,
        },
    ];
    for (n, command) in commands.into_iter().enumerate() {
        ok(run(&mut state, &mut log, &format!("t{n}"), command, 0));
    }
    (state, log)
}

fn retract(workspace: &str, from: &str, id: &str) -> Command {
    Command::RetractMessage {
        workspace_id: workspace.into(),
        from: Some(from.into()),
        message_id: Some(id.into()),
    }
}

/// A worktree's session sends through the publication of its repository
/// (`already_published` refuses it a link of its own), and shares its quota.
#[test]
fn a_worktree_session_sends_through_its_repositorys_publication() {
    let (mut state, mut log) = with_worktree();
    let mut from_tree = send_as(ERIN, None, "From the worktree", &[], true);
    if let Command::SendMessage { workspace_id, .. } = &mut from_tree {
        *workspace_id = "tree".into();
    }
    ok(run(&mut state, &mut log, "t-1", from_tree.clone(), 10));
    let published = outbox(&mut state, &mut log, 20).messages;
    assert_eq!(published.len(), 1, "{published:?}");
    assert_eq!(published[0].text, "From the worktree");
    for n in 0..7 {
        ok(run(
            &mut state,
            &mut log,
            &format!("w-{n}"),
            send("From main", &[], true),
            30 + n,
        ));
    }
    let refused = run(&mut state, &mut log, "t-2", from_tree, 40);
    assert_eq!(code(refused), "remote_messages_quota");
    // Its sender withdraws it from the repository's publication.
    ok(run(
        &mut state,
        &mut log,
        "r",
        retract("tree", ERIN, "t-1"),
        50,
    ));
    let published = outbox(&mut state, &mut log, 60).messages;
    assert_eq!(published.len(), 7);
    assert!(published.iter().all(|message| message.text == "From main"));
}

/// A message still published stays retractable however many local
/// messages follow it, by its sender only; once it leaves the window it
/// ages out of the history as before.
#[test]
fn a_published_message_stays_retractable_past_the_local_history() {
    let (mut state, mut log) = ready(Some(true));
    ok(run(
        &mut state,
        &mut log,
        "r-1",
        send("Hold off", &[], true),
        10,
    ));
    for n in 0..64 {
        ok(run(
            &mut state,
            &mut log,
            &format!("l-{n}"),
            send_as(CAROL, None, "local", &[], false),
            20,
        ));
    }
    let refused = run(&mut state, &mut log, "x", retract("work", CAROL, "r-1"), 30);
    assert_eq!(code(refused), "not_sender");
    ok(run(
        &mut state,
        &mut log,
        "y",
        retract("work", ALICE, "r-1"),
        30,
    ));
    assert!(outbox(&mut state, &mut log, 40).messages.is_empty());
    // A later one, past its window and 64 newer messages, is gone.
    ok(run(
        &mut state,
        &mut log,
        "r-2",
        send("Again", &[], true),
        50,
    ));
    let later = 50 + REMOTE_MESSAGE_MS;
    for n in 0..64 {
        ok(run(
            &mut state,
            &mut log,
            &format!("k-{n}"),
            send_as(CAROL, None, "local", &[], false),
            later,
        ));
    }
    let refused = run(
        &mut state,
        &mut log,
        "z",
        retract("work", ALICE, "r-2"),
        later,
    );
    assert_eq!(code(refused), "unknown_message");
}

/// A teammate's message takes the briefing as a local one does: an
/// in-flight signature from another worktree waits, counted, and is not
/// recorded as told until a briefing shows it.
#[test]
fn a_remote_message_defers_in_flight_notices_to_the_next_briefing() {
    let (mut state, mut log) = with_worktree();
    for (session, path) in [(ERIN, "src/quota.rs"), (ALICE, "src/routes.rs")] {
        ok(run(
            &mut state,
            &mut log,
            &format!("o-{session}"),
            Command::Observe {
                session_id: session.into(),
                operation_id: format!("op-{session}"),
                source: "test".into(),
                tool: "Edit".into(),
                paths: vec![path.into()],
                result: langspan_core::ToolResult::Succeeded,
                lease_id: None,
            },
            100,
        ));
    }
    ok(receive(
        &mut state,
        &mut log,
        "o1",
        theirs(1, vec![message("m-20", "Changing the upload API.")]),
    ));
    let prepared = || Command::BriefPrepared {
        session_id: ALICE.into(),
        max_peers: 8,
        deliver: true,
        mid_turn: false,
        recent: false,
        recent_window_ms: None,
        mcp: false,
        changes_only: false,
        confirm: false,
        confirm_messages: false,
        confirm_inflight: false,
        defer_messages: false,
        remote_messages: true,
        left: Vec::new(),
        inflight: vec![langspan_core::InflightSymbol {
            workspace_id: "tree".into(),
            path: "src/quota.rs".into(),
            name: "quota".into(),
            kind: "function".into(),
            signature: "pub fn quota(user: &User) -> u64".into(),
            mentioned_in: vec!["src/routes.rs".into()],
            renamed_from: None,
        }],
        inflight_partial: false,
        mentioned: Default::default(),
        typed: Default::default(),
    };
    let briefed = |outcome| match ok(outcome) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    };
    let busy = briefed(run(&mut state, &mut log, "b1", prepared(), 1_000));
    assert_eq!(texts(&busy), ["Changing the upload API."]);
    assert!(busy.inflight.is_empty(), "{busy:?}");
    assert_eq!(busy.omitted_inflight, 1);
    assert!(
        !log.iter()
            .any(|event| matches!(event, Event::InflightDelivered { .. })),
        "nothing shown is recorded as told"
    );
    let next = briefed(run(&mut state, &mut log, "b2", prepared(), 2_000));
    assert!(next.remote_messages.is_empty());
    assert_eq!(next.inflight.len(), 1, "{next:?}");
    // The remembered signature left the deferred notice out, so the
    // briefing that shows it is news (review of #651).
    assert!(next.changed, "{next:?}");
}
