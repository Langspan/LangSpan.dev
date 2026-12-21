mod support;

use langspan::store::Store;
use langspan_core::{Command, LeaseStatus, Outcome};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};

struct Database {
    directory: PathBuf,
}

impl Database {
    fn new() -> Self {
        let directory = support::scratch_dir("langspan-store-test");
        Self { directory }
    }

    fn path(&self) -> PathBuf {
        self.directory.join("state.sqlite")
    }

    fn connection(&self) -> Connection {
        Connection::open(self.path()).expect("open real SQLite fixture")
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.directory) {
            eprintln!("failed to clean up SQLite test fixture: {error}");
        }
    }
}

fn execute(store: &mut Store, id: &str, command: Command, now: u64) -> Outcome {
    store
        .execute(id, &command, &command, now)
        .expect("execute fixture command")
        .outcome
}

fn register(store: &mut Store) {
    assert!(matches!(
        execute(
            store,
            "workspace-registration",
            Command::WorkspaceRegister {
                workspace_id: "workspace".into(),
                root: "/test-workspace".into(),
            },
            0
        ),
        Outcome::Workspace { .. }
    ));
    assert!(matches!(
        execute(
            store,
            "session-registration",
            Command::SessionRegister {
                session_id: "session".into(),
                workspace_id: "workspace".into(),
                parent: None,
                headless: false,
            },
            0
        ),
        Outcome::Session { .. }
    ));
}

#[test]
fn swarm_start_receipt_survives_restart_and_old_clients_keep_their_dashboard() {
    use langspan::protocol::{
        Capabilities, PROTOCOL_VERSION, Request, Response, encode_with, fits_with,
    };
    let request: Request =
        serde_json::from_slice(include_bytes!("../fixtures/swarm-start-command-v10.json")).unwrap();
    let command = request.command;
    let earlier = Capabilities::negotiate(PROTOCOL_VERSION, None);
    assert!(!fits_with(earlier, &command));
    assert!(fits_with(Capabilities::ALL, &command));
    let db = Database::new();
    let mut store = Store::open(&db.path()).unwrap();
    execute(
        &mut store,
        "register-app",
        Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/work/app".into(),
        },
        0,
    );
    let started = store.execute("start", &command, &command, 1).unwrap();
    assert!(matches!(started.outcome, Outcome::Swarm { .. }) && !started.replayed);
    drop(store);
    let mut store = Store::open(&db.path()).unwrap();
    let replay = store.execute("start", &command, &command, 2).unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.outcome, started.outcome);
    let page = execute(
        &mut store,
        "events",
        Command::Events {
            after: 0,
            limit: 100,
        },
        3,
    );
    let Outcome::Events { events } = page else {
        panic!("expected an event page")
    };
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e.event, langspan_core::Event::SwarmStarted { .. }))
            .count(),
        1
    );

    let dashboard = Response {
        version: PROTOCOL_VERSION,
        request_id: "dashboard".into(),
        replayed: false,
        generation: store.state().generation(),
        lease_valid: None,
        outcome: execute(&mut store, "dashboard", Command::Dashboard, 4),
    };
    let field = |caps| {
        let wire = encode_with(caps, None, &dashboard).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&wire).unwrap();
        value.pointer("/outcome/dashboard/swarms").cloned()
    };
    assert!(field(earlier).is_none());
    assert_eq!(field(Capabilities::ALL).unwrap()[0]["swarm_id"], "s1");
}

#[test]
fn member_rebind_replays_its_receipt_and_invalidates_the_old_grant() {
    use serde_json::{Value, json};
    let db = Database::new();
    let mut store = Store::open(&db.path()).unwrap();
    let old = "claude-code.first";
    let new = "claude-code.second";
    let register = |id| json!({"op":"session_register","workspace_id":"w","session_id":id});
    let attach = |id| json!({"op":"swarm_attach","swarm_id":"s","session_id":id,"member":"worker","pane_id":"%1"});
    let send = |store: &mut Store, key, value: Value| {
        let cmd: Command = serde_json::from_value(value).unwrap();
        store.execute(key, &cmd, &cmd, 1).unwrap()
    };
    for (key, cmd) in [
        (
            "workspace",
            json!({"op":"workspace_register","workspace_id":"w","root":"/repo"}),
        ),
        (
            "swarm",
            json!({"op":"swarm_start","workspace_id":"w","swarm_id":"s","members":[{"name":"worker","host":"claude-code","lead":true,"session_id":old}]}),
        ),
        (
            "pane",
            json!({"op":"observe_swarm","swarm_id":"s","step":{"step":"started","member":"worker","pane_id":"%1","pid":1}}),
        ),
        ("old", register(old)),
        ("join", attach(old)),
        (
            "add",
            json!({"op":"task_add","session_id":old,"title":"Parser"}),
        ),
        (
            "claim",
            json!({"op":"task_update","session_id":old,"task_id":"t1","action":"claim"}),
        ),
        ("new", register(new)),
    ] {
        assert!(
            !matches!(send(&mut store, key, cmd).outcome, Outcome::Error { .. }),
            "{key}"
        );
    }
    let grant = admission(old, "parser.rs", 1000);
    assert_eq!(
        store
            .execute("grant", &grant, &grant, 1)
            .unwrap()
            .lease_valid,
        Some(true)
    );
    let bound = send(&mut store, "bind", attach(new));
    assert!(matches!(bound.outcome, Outcome::Swarm { .. }));
    let old_grant = store.execute("grant", &grant, &grant, 2).unwrap();
    assert!(old_grant.replayed);
    assert_eq!(old_grant.lease_valid, Some(false));
    drop(store);
    let mut store = Store::open(&db.path()).unwrap();
    let retry = send(&mut store, "bind", attach(new));
    assert!(retry.replayed);
    assert_eq!(retry.outcome, bound.outcome);
    send(&mut store, "new-generation", register(new));
    assert_eq!(
        send(&mut store, "duplicate", attach(new)).outcome,
        bound.outcome
    );
    let listed = send(
        &mut store,
        "list",
        json!({"op":"task_list","session_id":new}),
    )
    .outcome;
    assert!(
        matches!(listed,Outcome::TaskLedger{tasks,..} if tasks.len()==1 && tasks[0].owner.as_deref()==Some(new))
    );
    let page = send(
        &mut store,
        "events",
        json!({"op":"events","after":0,"limit":100}),
    )
    .outcome;
    assert!(
        matches!(page,Outcome::Events{events} if events.iter().filter(|r|matches!(r.event,langspan_core::Event::SwarmMemberRebound{..})).count()==1)
    );
}

#[test]
fn swarm_terminal_and_server_loss_receipts_replay_once_after_restart() {
    use langspan::protocol::Request;
    use langspan_core::{Event, SwarmEnd, SwarmExitReason, SwarmStep, SwarmTarget, SwarmTerminal};
    let db = Database::new();
    let mut store = Store::open(&db.path()).unwrap();
    let request: Request =
        serde_json::from_str(include_str!("../fixtures/swarm-start-command-v10.json")).unwrap();
    execute(
        &mut store,
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/work/app".into(),
        },
        0,
    );
    let started = execute(&mut store, "start", request.command, 1);
    assert!(matches!(started,Outcome::Swarm{swarm} if swarm.terminal.is_none()));
    let observe = |step| Command::ObserveSwarm {
        swarm_id: "s1".into(),
        step,
    };
    let opened = observe(SwarmStep::Opened {
        terminal: SwarmTerminal {
            socket_path: "/tmp/owner".into(),
            control_pane: "%4".into(),
            window_id: "@3".into(),
            target: SwarmTarget::Enclosing {
                session_id: "$2".into(),
            },
        },
    });
    let original = execute(&mut store, "opened", opened.clone(), 2);
    drop(store);
    let mut store = Store::open(&db.path()).unwrap();
    assert_eq!(
        execute(
            &mut store,
            "read",
            Command::SwarmGet {
                swarm_id: None,
                workspace_id: "app".into()
            },
            3
        ),
        original
    );
    let retry = store.execute("opened", &opened, &opened, 4).unwrap();
    assert!(retry.replayed);
    assert_eq!(retry.outcome, original);
    let gone = observe(SwarmStep::ServerGone);
    assert!(
        matches!(execute(&mut store,"opened",gone.clone(),5),Outcome::Error{code,..} if code=="request_id_conflict")
    );
    let ended = execute(&mut store, "loss", gone.clone(), 6);
    assert!(
        matches!(&ended,Outcome::Swarm{swarm} if matches!(swarm.ended,Some(SwarmEnd{reason:SwarmExitReason::ServerGone,..})))
    );
    drop(store);
    let mut store = Store::open(&db.path()).unwrap();
    let retry = store.execute("loss", &gone, &gone, 7).unwrap();
    assert!(retry.replayed);
    assert_eq!(retry.outcome, ended);
    let Outcome::Events { events } = execute(
        &mut store,
        "events",
        Command::Events {
            after: 0,
            limit: 100,
        },
        8,
    ) else {
        panic!("expected events");
    };
    let observations: Vec<_> = events
        .iter()
        .filter_map(|r| match &r.event {
            Event::SwarmOpened { .. } => Some("opened"),
            Event::SwarmMemberExited {
                reason: Some(SwarmExitReason::ServerGone),
                ..
            } => Some("exited"),
            Event::SwarmEnded { .. } => Some("ended"),
            _ => None,
        })
        .collect();
    assert_eq!(observations, ["opened", "exited", "ended"]);
}

#[test]
fn task_retries_after_restart_keep_one_event_and_the_original_reply() {
    use langspan::protocol::{Capabilities, PROTOCOL_VERSION, Request, fits_with};
    use langspan_core::Event;
    use serde_json::json;

    let db = Database::new();
    let mut store = Store::open(&db.path()).unwrap();
    let id = "claude-code.swarm1";
    for (key, command) in [
        (
            "workspace",
            json!({"op":"workspace_register","workspace_id":"app","root":"/work/app"}),
        ),
        (
            "start",
            json!({"op":"swarm_start","swarm_id":"s1","workspace_id":"app","members":[{"name":"lead","host":"claude-code","session_id":id,"lead":true}]}),
        ),
        (
            "register",
            json!({"op":"session_register","session_id":id,"workspace_id":"app"}),
        ),
        (
            "attach",
            json!({"op":"swarm_attach","session_id":id,"swarm_id":"s1"}),
        ),
    ] {
        assert!(!matches!(
            execute(&mut store, key, serde_json::from_value(command).unwrap(), 1),
            Outcome::Error { .. }
        ));
    }
    let mut receipts = Vec::new();
    let swarm_only = ["swarms".to_owned()];
    for wire in [
        include_str!("../fixtures/task-add-command-v10.json"),
        include_str!("../fixtures/task-update-command-v10.json"),
        include_str!("../fixtures/task-list-command-v10.json"),
    ] {
        let req: Request = serde_json::from_str(wire).unwrap();
        assert!(!fits_with(
            Capabilities::negotiate(PROTOCOL_VERSION, Some(&swarm_only)),
            &req.command
        ));
        assert!(fits_with(Capabilities::ALL, &req.command));
        let first = store
            .execute(&req.request_id, &req.command, &req.command, 2)
            .unwrap();
        assert!(!first.replayed && matches!(first.outcome, Outcome::TaskLedger { .. }));
        if !matches!(req.command, Command::TaskList { .. }) {
            receipts.push((req, first.outcome));
        }
    }
    drop(store);
    let mut store = Store::open(&db.path()).unwrap();
    for (req, expected) in receipts {
        let reply = store
            .execute(&req.request_id, &req.command, &req.command, 3)
            .unwrap();
        assert!(reply.replayed);
        assert_eq!(reply.outcome, expected);
    }
    let page = execute(
        &mut store,
        "events",
        Command::Events {
            after: 0,
            limit: 100,
        },
        4,
    );
    let Outcome::Events { events } = page else {
        panic!("expected events")
    };
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e.event, Event::TaskAdded { .. }))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e.event, Event::TaskChanged { .. }))
            .count(),
        1
    );
}

#[test]
fn semantic_tool_input_is_part_of_durable_retry_identity() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let command = Command::AdmitTool {
        session_id: "session".into(),
        paths: vec!["a.rs".into()],
        ttl_ms: 1000,
        operation: langspan_core::ToolIdentity {
            operation_id: "operation".into(),
            source: "codex".into(),
            tool: "apply_patch".into(),
            input_digest: "a".repeat(64),
        },
        base: Vec::new(),
        regions: Vec::new(),
        overwrites: Vec::new(),
        whole_file: Vec::new(),
        keys: Vec::new(),
        called: Vec::new(),
        exclusive_files: false,
        revalidated_from: Vec::new(),
        git_ignored: None,
    };
    assert!(matches!(
        execute(&mut store, "tool-admit", command.clone(), 1),
        Outcome::Admitted { .. }
    ));
    let mut changed = command.clone();
    if let Command::AdmitTool { operation, .. } = &mut changed {
        operation.input_digest = "b".repeat(64);
    }
    assert!(
        matches!(execute(&mut store, "tool-admit", changed, 2), Outcome::Error {code,..} if code == "request_id_conflict")
    );
    drop(store);
    let mut reopened = Store::open(&database.path()).unwrap();
    let replay = reopened
        .execute("tool-admit", &command, &command, 0)
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.lease_valid, Some(false));
}

#[test]
fn observation_pages_fit_frames_and_the_cursor_loses_no_records() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    for index in 0..30 {
        let command = Command::ObserveDisk {
            workspace_id: "workspace".into(),
            path: format!("{index:03}-{}", "x".repeat(400)),
            before: None,
            after: langspan_core::FileState::Present {
                digest: "a".repeat(64),
                kind: langspan_core::FileKind::Regular,
            },
            related_operation_ids: (0..64)
                .map(|n| format!("op-{n:03}-{}", "x".repeat(100)))
                .collect(),
        };
        assert!(matches!(
            execute(&mut store, &format!("disk-{index}"), command, index + 1),
            Outcome::DiskObserved { .. }
        ));
    }
    let mut after = 0;
    let mut count = 0;
    loop {
        let outcome = execute(
            &mut store,
            "read-changes",
            Command::Changes {
                workspace_id: "workspace".into(),
                after,
                limit: 1000,
            },
            31,
        );
        assert!(
            langspan::protocol::encode(&outcome).is_ok(),
            "page exceeds transport frame"
        );
        let Outcome::Changes { events, .. } = outcome else {
            panic!("missing changes projection: {outcome:?}")
        };
        if events.is_empty() {
            break;
        }
        assert!(
            events.len() < 30,
            "byte budget must page before count limit"
        );
        assert!(events.iter().all(|event| event.seq > after));
        after = events.last().unwrap().seq;
        count += events.len();
    }
    assert_eq!(count, 30);
    let events = execute(
        &mut store,
        "events-read",
        Command::Events {
            after: 0,
            limit: 1000,
        },
        31,
    );
    assert!(
        langspan::protocol::encode(&events).is_ok(),
        "event pages also need a byte budget"
    );
}

fn scan_fixture(digest: char, dirty: bool) -> langspan::git::observer::Snapshot {
    use langspan::git::observer::{BranchRecord, FileKind, FileVersion, Snapshot};
    Snapshot {
        root: "/test-workspace".into(),
        common_dir: "/test-workspace/.git".into(),
        head: Some("1".repeat(40)),
        head_tree: Some("2".repeat(40)),
        branch: Some("main".into()),
        files: std::collections::BTreeMap::from([(
            "a.rs".into(),
            FileVersion {
                digest: Some(digest.to_string().repeat(64)),
                kind: FileKind::Regular,
                dirty,
                conflicted: false,
            },
        )]),
        branches: vec![BranchRecord {
            name: "main".into(),
            commit: "1".repeat(40),
            tree: "2".repeat(40),
        }],
        ..Snapshot::default()
    }
}

fn changes(
    store: &mut Store,
) -> (
    Vec<langspan_core::RecordedEvent>,
    Option<langspan_core::ScanSummary>,
) {
    let outcome = execute(
        store,
        "read-scan",
        Command::Changes {
            workspace_id: "workspace".into(),
            after: 0,
            limit: 1000,
        },
        100,
    );
    let Outcome::Changes { events, scan } = outcome else {
        panic!("unexpected changes outcome: {outcome:?}")
    };
    (events, scan)
}

#[test]
fn complete_git_scan_retains_baseline_across_restart_without_claiming_an_author() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let baseline = scan_fixture('a', false);
    assert_eq!(
        store.record_scan("workspace", &baseline, 1).unwrap(),
        2,
        "HEAD and local branch baseline"
    );
    assert!(
        changes(&mut store)
            .0
            .iter()
            .all(|event| matches!(event.event, langspan_core::Event::BranchObserved { .. }))
    );
    let changed = scan_fixture('b', true);
    assert_eq!(store.record_scan("workspace", &changed, 2).unwrap(), 1);
    let (events, summary) = changes(&mut store);
    let observation = events
        .iter()
        .find_map(|event| match &event.event {
            langspan_core::Event::DiskObserved { observation } => Some(observation),
            _ => None,
        })
        .unwrap();
    assert!(
        observation.before.is_some(),
        "previous complete scan supplies a known baseline"
    );
    assert!(
        observation.related_operation_ids.is_empty(),
        "filesystem timing is not an author proof"
    );
    assert_eq!(summary.unwrap().observed_at_ms, 2);
    drop(store);
    let mut reopened = Store::open(&database.path()).unwrap();
    assert_eq!(
        reopened.record_scan("workspace", &changed, 3).unwrap(),
        0,
        "restart must not duplicate unchanged facts"
    );
    let (_, summary) = changes(&mut reopened);
    assert_eq!(summary.unwrap().generation, reopened.state().generation());
}

#[test]
fn initial_dirty_file_has_unknown_before_and_symlink_identity_survives() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let mut snapshot = scan_fixture('a', true);
    store.record_scan("workspace", &snapshot, 1).unwrap();
    let (events, _) = changes(&mut store);
    assert!(events.iter().any(|event| matches!(&event.event, langspan_core::Event::DiskObserved {observation} if observation.before.is_none())));
    snapshot.files.get_mut("a.rs").unwrap().kind = langspan::git::observer::FileKind::Symlink;
    assert_eq!(
        store.record_scan("workspace", &snapshot, 2).unwrap(),
        1,
        "same digest with different file kind is a change"
    );
    let (events, _) = changes(&mut store);
    let json = serde_json::to_string(&events.last().unwrap().event).unwrap();
    assert!(
        json.contains("symlink"),
        "persisted observation lost the file kind: {json}"
    );
}

#[test]
fn scan_projection_and_events_commit_together_or_leave_the_previous_scan() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    store
        .record_scan("workspace", &scan_fixture('a', false), 1)
        .unwrap();
    let before = event_count(&database.connection());
    database.connection().execute_batch("CREATE TRIGGER reject_scan BEFORE UPDATE ON git_snapshots BEGIN SELECT RAISE(ABORT, 'injected projection failure'); END;").unwrap();
    let error = store
        .record_scan("workspace", &scan_fixture('b', true), 2)
        .unwrap_err();
    assert!(error.to_string().contains("injected projection failure"));
    assert_eq!(
        event_count(&database.connection()),
        before,
        "rolled-back snapshot must not leave orphan change facts"
    );
    assert_eq!(changes(&mut store).1.unwrap().observed_at_ms, 1);
    database
        .connection()
        .execute_batch("DROP TRIGGER reject_scan")
        .unwrap();
    assert_eq!(
        store
            .record_scan("workspace", &scan_fixture('b', true), 3)
            .unwrap(),
        1
    );
}

#[test]
fn scan_from_a_different_root_cannot_replace_the_registered_workspace() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let mut snapshot = scan_fixture('a', false);
    snapshot.root = "/different-workspace".into();
    let before = event_count(&database.connection());
    assert!(store.record_scan("workspace", &snapshot, 1).is_err());
    assert_eq!(event_count(&database.connection()), before);
    assert!(changes(&mut store).1.is_none());
}

fn admission(session: &str, path: &str, ttl_ms: u64) -> Command {
    Command::Admit {
        session_id: session.into(),
        paths: vec![path.into()],
        ttl_ms,
    }
}

fn event_count(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
        .expect("count committed events")
}

#[test]
fn restart_retains_history_and_intent_but_never_revives_a_grant() {
    let database = Database::new();
    let command = admission("session", "src/api.rs", 100);
    let first_generation;
    let original;
    {
        let mut store = Store::open(&database.path()).expect("initialize store");
        first_generation = store.state().generation();
        register(&mut store);
        execute(
            &mut store,
            "intent",
            Command::IntentSet {
                ttl_ms: None,
                session_id: "session".into(),
                paths: vec!["src/api.rs".into()],
                summary: "update API".into(),
            },
            1,
        );
        original = store.execute("grant", &command, &command, 2).unwrap();
        assert_eq!(original.lease_valid, Some(true));
    }

    let mut reopened = Store::open(&database.path()).expect("recover store");
    assert_eq!(reopened.state().generation(), first_generation + 1);
    assert_eq!(
        reopened.state().intents()["session"].generation,
        first_generation
    );
    assert_eq!(
        reopened.state().leases()["grant"].status,
        LeaseStatus::Invalidated
    );
    let replay = reopened.replay("grant", &command, 3).unwrap().unwrap();
    assert_eq!(replay.outcome, original.outcome);
    assert!(replay.replayed);
    assert_eq!(replay.lease_valid, Some(false));
    assert_eq!(replay.generation, first_generation + 1);
}

#[test]
fn expiry_is_durable_and_retry_keeps_the_original_outcome() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let command = admission("session", "src/api.rs", 10);
    let original = store.execute("grant", &command, &command, 100).unwrap();
    let replay = store.replay("grant", &command, 110).unwrap().unwrap();
    assert_eq!(replay.outcome, original.outcome);
    assert_eq!(replay.lease_valid, Some(false));
    assert_eq!(store.state().leases()["grant"].status, LeaseStatus::Expired);
    let count = event_count(&database.connection());
    store.refresh(111).unwrap();
    assert_eq!(
        event_count(&database.connection()),
        count,
        "expiry is not duplicated"
    );
    drop(store);
    let reopened = Store::open(&database.path()).unwrap();
    assert_eq!(
        reopened.state().leases()["grant"].status,
        LeaseStatus::Expired
    );
}

#[test]
fn replay_uses_the_original_command_not_later_path_preparation() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let original = admission("session", "src/alias.rs", 100);
    let prepared = admission("session", "src/target.rs", 100);
    let first = store.execute("grant", &original, &prepared, 1).unwrap();
    assert_eq!(store.state().leases()["grant"].paths, vec!["src/target.rs"]);
    let changed_preparation = admission("session", "src/other.rs", 100);
    let replay = store
        .execute("grant", &original, &changed_preparation, 2)
        .unwrap();
    assert_eq!(replay.outcome, first.outcome);
    assert!(replay.replayed);
    let conflict = store.replay("grant", &prepared, 2).unwrap().unwrap();
    assert!(
        matches!(conflict.outcome, Outcome::Error { ref code, .. } if code == "request_id_conflict")
    );
    assert_eq!(store.state().leases().len(), 1);
}

#[test]
fn denied_and_completed_requests_replay_without_taking_fresh_authority() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    execute(
        &mut store,
        "second-session",
        Command::SessionRegister {
            session_id: "other".into(),
            workspace_id: "workspace".into(),
            parent: None,
            headless: false,
        },
        0,
    );
    execute(
        &mut store,
        "first-grant",
        admission("session", "src/api.rs", 100),
        1,
    );
    let denied_command = admission("other", "src/api.rs", 100);
    let denied = store
        .execute("denied", &denied_command, &denied_command, 2)
        .unwrap();
    assert!(matches!(denied.outcome, Outcome::Conflict { .. }));
    let complete = Command::Complete {
        session_id: "session".into(),
        lease_id: "first-grant".into(),
    };
    let completed = store.execute("complete", &complete, &complete, 3).unwrap();
    assert!(matches!(completed.outcome, Outcome::Completed { .. }));
    assert_eq!(completed.lease_valid, Some(false));
    let completed_replay = store.replay("complete", &complete, 4).unwrap().unwrap();
    assert_eq!(completed_replay.outcome, completed.outcome);
    assert_eq!(completed_replay.lease_valid, Some(false));
    let denied_replay = store.replay("denied", &denied_command, 4).unwrap().unwrap();
    assert_eq!(denied_replay.outcome, denied.outcome);
    assert!(denied_replay.replayed);
    assert!(matches!(
        execute(&mut store, "fresh-grant", denied_command, 5),
        Outcome::Admitted { .. }
    ));
}

#[test]
fn a_workspace_busy_refusal_replays_for_its_request_id_after_the_cause_clears() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    execute(
        &mut store,
        "grant",
        admission("session", "src/api.rs", 100),
        1,
    );
    let remove = Command::WorkspaceRemove {
        workspace_id: "workspace".into(),
        apply: true,
    };
    let busy = execute(&mut store, "remove", remove.clone(), 2);
    assert!(
        matches!(&busy, Outcome::Error { code, .. } if code == "workspace_busy"),
        "{busy:?}"
    );
    let complete = Command::Complete {
        session_id: "session".into(),
        lease_id: "grant".into(),
    };
    execute(&mut store, "complete", complete, 3);
    let replayed = store.execute("remove", &remove, &remove, 4).unwrap();
    assert!(replayed.replayed);
    assert_eq!(replayed.outcome, busy);
    assert!(matches!(
        execute(&mut store, "remove-again", remove, 5),
        Outcome::WorkspaceRemoval { applied: true, .. }
    ));
}

#[test]
fn receipt_failure_rolls_back_events_and_does_not_publish_state() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let connection = database.connection();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_receipt BEFORE INSERT ON receipts
         WHEN NEW.request_id = 'failing-intent'
         BEGIN SELECT RAISE(ABORT, 'injected receipt write failure'); END;",
        )
        .unwrap();
    let before = store.state().clone();
    let events_before = event_count(&connection);
    let command = Command::IntentSet {
        ttl_ms: None,
        session_id: "session".into(),
        paths: vec!["src/api.rs".into()],
        summary: "atomic write".into(),
    };
    let failure = store
        .execute("failing-intent", &command, &command, 1)
        .unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("injected receipt write failure")
    );
    assert_eq!(
        store.state(),
        &before,
        "uncommitted state must never be published"
    );
    assert_eq!(
        event_count(&connection),
        events_before,
        "event and receipt are atomic"
    );
    let receipts: i64 = connection
        .query_row(
            "SELECT count(*) FROM receipts WHERE request_id = 'failing-intent'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(receipts, 0);
    connection
        .execute_batch("DROP TRIGGER reject_receipt")
        .unwrap();
    let retried = store
        .execute("failing-intent", &command, &command, 2)
        .unwrap();
    assert!(!retried.replayed);
    assert!(matches!(retried.outcome, Outcome::Intent { .. }));
    assert_eq!(event_count(&connection), events_before + 1);
}

#[test]
fn read_requests_are_current_uncached_and_event_cursors_are_bounded() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    assert!(store.replay("read", &Command::Status, 0).unwrap().is_none());
    let first = store
        .execute("read", &Command::Status, &Command::Status, 0)
        .unwrap();
    execute(
        &mut store,
        "intent",
        Command::IntentSet {
            ttl_ms: None,
            session_id: "session".into(),
            paths: vec!["src/api.rs".into()],
            summary: "new activity".into(),
        },
        1,
    );
    let second = store
        .execute("read", &Command::Status, &Command::Status, 2)
        .unwrap();
    assert!(!second.replayed);
    assert_ne!(first.outcome, second.outcome);
    let command = Command::Events { after: 1, limit: 2 };
    let events = store.execute("read", &command, &command, 2).unwrap();
    match events.outcome {
        Outcome::Events { events } => {
            assert_eq!(events.len(), 2);
            assert!(events[0].seq > 1 && events[1].seq > events[0].seq);
        }
        other => panic!("expected event history, got {other:?}"),
    }
    for limit in [0, 1001] {
        assert!(matches!(
            execute(&mut store, "read", Command::Events { after: 0, limit }, 2),
            Outcome::Error { .. }
        ));
    }
    let count: i64 = database
        .connection()
        .query_row(
            "SELECT count(*) FROM receipts WHERE request_id = 'read'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

fn open_fails_without_appending(path: &Path) {
    let connection = Connection::open(path).unwrap();
    let before = event_count(&connection);
    assert!(
        Store::open(path).is_err(),
        "corrupt persistence must not be reset"
    );
    assert_eq!(event_count(&connection), before);
}

#[test]
fn malformed_events_fail_closed_instead_of_resetting_history() {
    let database = Database::new();
    {
        let mut store = Store::open(&database.path()).unwrap();
        register(&mut store);
    }
    database
        .connection()
        .execute_batch("UPDATE events SET event_json = '{broken' WHERE seq = 1")
        .unwrap();
    open_fails_without_appending(&database.path());
}

/// The newest build that wrote to the store, as `open` records it (ADR 0038).
fn newest_writer(database: &Database) -> String {
    database
        .connection()
        .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
        .unwrap()
}

fn assert_newer_store_refusal(error: &str, expected_newer: &str, path: &Path) {
    assert!(!error.contains('\n'), "expected single-line error: {error}");
    assert!(!error.contains("unknown variant"), "{error}");
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state.sqlite3");
    let wal = format!("{name}-wal");
    let shm = format!("{name}-shm");
    for forbidden in ["state directory", "state dir", "store directory"] {
        assert!(
            !error.contains(forbidden),
            "refusal must not tell users to move {forbidden}: {error}"
        );
    }
    let primary = format!("start LangSpan {expected_newer} or later");
    let primary_pos = error
        .find(&primary)
        .unwrap_or_else(|| panic!("{primary:?} missing from: {error}"));
    let stop_pos = error
        .find("stop the daemon")
        .unwrap_or_else(|| panic!("\"stop the daemon\" missing from: {error}"));
    let aside_pos = error
        .find("aside")
        .unwrap_or_else(|| panic!("\"aside\" missing from: {error}"));
    assert!(
        primary_pos < stop_pos && stop_pos < aside_pos,
        "upgrade guidance must precede fallback move-aside instruction: {error}"
    );
    if let Some(parent) = path.parent() {
        let dir = parent.display().to_string();
        assert!(
            error.contains(&dir),
            "expected state directory path {dir:?} in refusal: {error}"
        );
    }
    for part in [
        format!("LangSpan {expected_newer}"),
        format!("this build ({})", env!("CARGO_PKG_VERSION")),
        path.display().to_string(),
        wal,
        shm,
        "discards coordination history".to_string(),
    ] {
        assert!(error.contains(&part), "{part:?} missing from: {error}");
    }
}

/// Rollback (ADR 0038): a later build records itself and an event kind this
/// build has no variant for. This build, playing the earlier one, refuses
/// with one line naming the build that can read the store.
#[test]
fn an_earlier_build_refuses_a_newer_store_with_one_line_naming_the_build_needed() {
    let database = Database::new();
    {
        let mut store = Store::open(&database.path()).unwrap();
        register(&mut store);
    }
    database
        .connection()
        .execute_batch(
            r#"UPDATE newest_writer SET version = '99.1.0';
               INSERT INTO events (event_json, recorded_at_ms)
               VALUES ('{"type":"a_kind_from_a_newer_build"}', 0);"#,
        )
        .unwrap();
    let connection = database.connection();
    let before = event_count(&connection);
    let error = Store::open(&database.path())
        .err()
        .expect("an earlier build refuses the store")
        .to_string();
    assert_eq!(event_count(&connection), before, "the refusal appended");
    assert_newer_store_refusal(&error, "99.1.0", &database.path());
    assert_eq!(newest_writer(&database), "99.1.0");

    let state_dir = support::scratch_dir("langspan-newer-store-state");
    let store_path = state_dir.join("state.sqlite3");
    {
        let mut store = Store::open(&store_path).unwrap();
        register(&mut store);
    }
    Connection::open(&store_path)
        .unwrap()
        .execute_batch(
            r#"UPDATE newest_writer SET version = '99.1.0';
               INSERT INTO events (event_json, recorded_at_ms)
               VALUES ('{"type":"a_kind_from_a_newer_build"}', 0);"#,
        )
        .unwrap();
    let error = Store::open(&store_path)
        .err()
        .expect("an earlier build refuses state.sqlite3 from a newer build")
        .to_string();
    assert_newer_store_refusal(&error, "99.1.0", &store_path);
    for literal in ["state.sqlite3", "state.sqlite3-wal", "state.sqlite3-shm"] {
        assert!(error.contains(literal), "{literal:?} missing from: {error}");
    }
    let _ = fs::remove_dir_all(&state_dir);
}

/// An earlier build that can read every event opens the store, and the
/// marker still names the newest build; an older marker is raised.
#[test]
fn the_newest_writer_is_kept_by_an_earlier_build_and_raised_by_a_later_one() {
    for (marked, expected) in [("99.1.0", "99.1.0"), ("0.53.0", env!("CARGO_PKG_VERSION"))] {
        let database = Database::new();
        {
            let mut store = Store::open(&database.path()).unwrap();
            register(&mut store);
        }
        database
            .connection()
            .execute("UPDATE newest_writer SET version = ?1", [marked])
            .unwrap();
        let store = Store::open(&database.path()).expect("the store opens");
        assert!(store.state().sessions().contains_key("session"), "{marked}");
        drop(store);
        assert_eq!(newest_writer(&database), expected, "{marked}");
    }
    for rejected in ["0.0.1", "not a version"] {
        let database = Database::new();
        {
            let mut store = Store::open(&database.path()).unwrap();
            register(&mut store);
        }
        database
            .connection()
            .execute("UPDATE newest_writer SET version = ?1", [rejected])
            .unwrap();
        let error = Store::open(&database.path())
            .err()
            .expect("below-floor or invalid newest_writer must be refused")
            .to_string();
        assert!(error.contains("LangSpan >= 0.53.0"), "{rejected}: {error}");
        assert_eq!(newest_writer(&database), rejected, "{rejected}");
    }
}

fn message_and_turn() -> [(&'static str, Command); 2] {
    [
        (
            "message",
            Command::SendMessage {
                workspace_id: "workspace".into(),
                from: None,
                to: Some("session".into()),
                text: "refresh now returns a new token".into(),
                paths: vec![],
                to_paths: vec![],
                to_symbol: None,
                remote: false,
                sender_source: None,
                now: false,
            },
        ),
        (
            "turn",
            Command::TakeTurn {
                workspace_id: "workspace".into(),
                onto: "main".into(),
                session_id: Some("session".into()),
                ttl_ms: 60_000,
                turn_id: None,
                queue: None,
            },
        ),
    ]
}

fn effects(store: &mut Store, name: &str) -> usize {
    let Outcome::Events { events } = execute(
        store,
        "events",
        Command::Events {
            after: 0,
            limit: 1000,
        },
        9,
    ) else {
        panic!("expected an event page");
    };
    events
        .iter()
        .filter(|e| {
            matches!(
                (name, &e.event),
                ("message", langspan_core::Event::MessageSent { .. })
                    | ("turn", langspan_core::Event::TurnTaken { .. })
            )
        })
        .count()
}

#[test]
fn a_retry_after_an_unreadable_receipt_does_not_repeat_an_effect_that_happened() {
    let mut repeated = Vec::new();
    let mut unsettled = Vec::new();
    for (name, command) in message_and_turn() {
        let database = Database::new();
        let mut store = Store::open(&database.path()).unwrap();
        register(&mut store);
        let original = execute(&mut store, "first", command.clone(), 1);
        drop(store);
        database
            .connection()
            .execute(
                "UPDATE receipts SET outcome_json = '{broken' WHERE request_id = 'first'",
                [],
            )
            .unwrap();
        let mut store = Store::open(&database.path()).unwrap();
        let retry = store.execute("first", &command, &command, 2).unwrap();
        if let Outcome::Error { message, .. } = &retry.outcome
            && message.contains("new request ID")
        {
            execute(&mut store, "second", command.clone(), 3);
        }
        let effects = effects(&mut store, name);
        if effects != 1 {
            repeated.push(format!(
                "{name}: {effects} effects, retry answered {:?}",
                retry.outcome
            ));
        } else if !retry.replayed || retry.outcome != original {
            unsettled.push(format!(
                "{name}: retry answered {:?}, the request answered {original:?}",
                retry.outcome
            ));
        }
    }
    assert!(repeated.is_empty(), "{repeated:#?}");
    assert!(unsettled.is_empty(), "{unsettled:#?}");
}

#[test]
fn a_retry_the_log_cannot_settle_is_refused_without_running_again() {
    let mut failures = Vec::new();
    for (case, damage) in [
        (
            "written before settlement",
            "UPDATE receipts SET outcome_json = '{broken', prepared_json = NULL, before_seq = NULL,
             decided_at_ms = NULL, event_count = NULL WHERE request_id = 'first'",
        ),
        (
            "decided again differently",
            "UPDATE receipts SET outcome_json = '{broken', decided_at_ms = decided_at_ms + 1
             WHERE request_id = 'first'",
        ),
    ] {
        for (name, command) in message_and_turn() {
            let database = Database::new();
            let mut store = Store::open(&database.path()).unwrap();
            register(&mut store);
            execute(&mut store, "first", command.clone(), 1);
            drop(store);
            database.connection().execute_batch(damage).unwrap();
            let mut store = Store::open(&database.path()).unwrap();
            let retry = store.execute("first", &command, &command, 2).unwrap();
            let effects = effects(&mut store, name);
            let refused = matches!(
                &retry.outcome,
                Outcome::Error { code, message }
                    if code == "receipt_unreadable"
                        && message.contains("not run again")
                        && !message.contains("new request ID")
            );
            if effects != 1 || !refused || retry.replayed {
                failures.push(format!("{case}, {name}: {effects} effects, {retry:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn an_unreadable_receipt_of_a_prepared_request_is_settled_in_its_prepared_form() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let original = admission("session", "src/alias.rs", 60_000);
    let prepared = admission("session", "src/target.rs", 60_000);
    let first = store.execute("grant", &original, &prepared, 1).unwrap();
    drop(store);
    database
        .connection()
        .execute(
            "UPDATE receipts SET outcome_json = '{broken' WHERE request_id = 'grant'",
            [],
        )
        .unwrap();
    let mut store = Store::open(&database.path()).unwrap();
    let retry = store.execute("grant", &original, &original, 2).unwrap();
    assert!(retry.replayed, "{retry:?}");
    assert_eq!(retry.outcome, first.outcome);
    assert_eq!(store.state().leases().len(), 1);
}

fn settlement_of(database: &Database, request_id: &str) -> (Option<i64>, Option<i64>) {
    database
        .connection()
        .query_row(
            "SELECT before_seq, event_count FROM receipts WHERE request_id = ?1",
            [request_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn break_outcome(database: &Database, request_id: &str) {
    database
        .connection()
        .execute(
            "UPDATE receipts SET outcome_json = '{broken' WHERE request_id = ?1",
            [request_id],
        )
        .unwrap();
}

fn refused_unsettled(execution: &langspan::store::Execution) -> bool {
    !execution.replayed
        && matches!(
            &execution.outcome,
            Outcome::Error { code, message }
                if code == "receipt_unreadable" && message.contains("not run again")
        )
}

#[test]
fn a_no_effect_request_with_an_unreadable_receipt_is_refused_not_replayed() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let command = Command::SendMessage {
        workspace_id: "workspace".into(),
        from: None,
        to: Some("nobody".into()),
        text: "no such recipient".into(),
        paths: vec![],
        to_paths: vec![],
        to_symbol: None,
        remote: false,
        sender_source: None,
        now: false,
    };
    let first = execute(&mut store, "first", command.clone(), 1);
    assert!(matches!(first, Outcome::Error { .. }), "{first:?}");
    drop(store);
    assert!(matches!(
        settlement_of(&database, "first"),
        (Some(_), Some(0))
    ));
    break_outcome(&database, "first");
    let mut store = Store::open(&database.path()).unwrap();
    let retry = store.execute("first", &command, &command, 2).unwrap();
    assert!(refused_unsettled(&retry), "{retry:?}");
}

#[test]
fn a_prepared_form_that_does_not_read_back_whole_is_not_stored_and_its_retry_is_refused() {
    let process = |pid| langspan_core::ProcessIdentity {
        pid,
        start_token: format!("start-{pid}"),
    };
    let resume = |exited| Command::SessionResume {
        session_id: "session".into(),
        process: process(2),
        exited,
    };
    let cases = [
        (
            "unserializable",
            Command::WorkspaceRegister {
                workspace_id: "second".into(),
                root: "/second-workspace".into(),
            },
            Command::WorkspaceRegisterVerified {
                workspace_id: "second".into(),
                root: "/second-workspace".into(),
                verified_overlaps: vec![],
            },
        ),
        ("skipped field", resume(None), resume(Some(process(1)))),
    ];
    for (case, original, prepared) in cases {
        let database = Database::new();
        let mut store = Store::open(&database.path()).unwrap();
        register(&mut store);
        store.execute("first", &original, &prepared, 1).unwrap();
        drop(store);
        assert_eq!(settlement_of(&database, "first"), (None, None), "{case}");
        break_outcome(&database, "first");
        let mut store = Store::open(&database.path()).unwrap();
        let retry = store.execute("first", &original, &original, 2).unwrap();
        assert!(refused_unsettled(&retry), "{case}: {retry:?}");
    }
}

/// A liveness reading that changes nothing keeps no receipt, but one the
/// coordinator refuses keeps its refusal, so a hook's advisory rejection
/// can be read back by its request ID.
#[test]
fn a_refused_liveness_reading_keeps_its_receipt_and_an_unchanged_one_does_not() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let observe = |pid| Command::ObserveSessionLiveness {
        session_id: "session".into(),
        process: langspan_core::ProcessIdentity {
            pid,
            start_token: format!("start-{pid}"),
        },
        status: langspan_core::LivenessStatus::Alive,
    };
    let receipts = |id: &str| -> i64 {
        database
            .connection()
            .query_row(
                "SELECT count(*) FROM receipts WHERE request_id = ?1",
                [id],
                |row| row.get(0),
            )
            .unwrap()
    };
    let first = execute(&mut store, "first", observe(7), 1);
    assert!(!matches!(first, Outcome::Error { .. }), "{first:?}");
    assert_eq!(receipts("first"), 1);
    let unchanged = execute(&mut store, "unchanged", observe(7), 20_000);
    assert!(!matches!(unchanged, Outcome::Error { .. }), "{unchanged:?}");
    assert_eq!(receipts("unchanged"), 0);
    let refused = execute(&mut store, "refused", observe(8), 30_000);
    assert!(matches!(refused, Outcome::Error { .. }), "{refused:?}");
    assert_eq!(receipts("refused"), 1);
}

#[test]
fn a_retry_whose_events_a_compaction_removed_is_refused() {
    const DAY_MS: u64 = 86_400_000;
    let start = 1_767_225_600_000;
    let wall = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(start));
    let open = |path: &Path| {
        let wall = wall.clone();
        Store::open_with_wall_clock(
            path,
            Box::new(move || wall.load(std::sync::atomic::Ordering::Relaxed)),
        )
        .unwrap()
    };
    let database = Database::new();
    let mut store = open(&database.path());
    register(&mut store);
    let command = Command::SessionRegister {
        session_id: "other".into(),
        workspace_id: "workspace".into(),
        parent: None,
        headless: false,
    };
    execute(&mut store, "first", command.clone(), 1);
    database
        .connection()
        .execute(
            "UPDATE receipts SET recorded_at_ms = ?1 WHERE request_id = 'first'",
            [i64::try_from(start + 1000 * DAY_MS).unwrap()],
        )
        .unwrap();
    wall.store(start + 100 * DAY_MS, std::sync::atomic::Ordering::Relaxed);
    let Outcome::Compaction { report } = store.compact(30, true).unwrap() else {
        panic!("expected a compaction report");
    };
    drop(store);
    let (Some(before_seq), Some(1..)) = settlement_of(&database, "first") else {
        panic!("the receipt keeps its settlement");
    };
    assert!(
        report.snapshot_seq > u64::try_from(before_seq).ok(),
        "{report:?}"
    );
    break_outcome(&database, "first");
    let mut store = open(&database.path());
    let retry = store.execute("first", &command, &command, 2).unwrap();
    assert!(refused_unsettled(&retry), "{retry:?}");
}

fn register_others(store: &mut Store, count: usize) {
    for n in 0..count {
        let id = format!("other-{n}");
        let command = Command::SessionRegister {
            session_id: id.clone(),
            workspace_id: "workspace".into(),
            parent: None,
            headless: false,
        };
        assert!(matches!(
            execute(store, &id, command, 1),
            Outcome::Session { .. }
        ));
    }
}

/// The coordinator writes a snapshot that deletes nothing every so many
/// events, so a start replays only the events after the newest one, and
/// rebuilds the state full replay gives (issue #1921).
#[test]
fn a_reopened_store_replays_only_the_events_after_its_last_snapshot() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    store.set_snapshot_every(8);
    register(&mut store);
    register_others(&mut store, 40);
    drop(store);
    let connection = database.connection();
    let (events, head): (i64, i64) = connection
        .query_row("SELECT count(*), max(seq) FROM events", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(events, head, "a snapshot deleted no event");
    let (snapshots, removing): (i64, i64) = connection
        .query_row(
            "SELECT count(*), count(*) FILTER (WHERE cutoff_ms > 0) FROM snapshots",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((snapshots, removing), (1, 0), "only the newest snapshot");
    let copy = database.directory.join("full-replay.sqlite");
    fs::copy(database.path(), &copy).unwrap();
    Connection::open(&copy)
        .unwrap()
        .execute("DELETE FROM snapshots", [])
        .unwrap();
    let at = u64::try_from(head).unwrap();
    let from_snapshot = langspan::store::rebuild::state_at(&database.path(), Some(at)).unwrap();
    let full = langspan::store::rebuild::state_at(&copy, Some(at)).unwrap();
    assert!(from_snapshot == full, "the snapshot and full replay differ");
    let store = Store::open(&database.path()).unwrap();
    assert!(
        store.replayed_at_open() < 8,
        "replayed {} of {head} events",
        store.replayed_at_open()
    );
    let full_store = Store::open(&copy).unwrap();
    assert!(full_store.replayed_at_open() >= at);
    assert_eq!(
        store.state().sessions().len(),
        full_store.state().sessions().len()
    );
}

/// A snapshot that deleted nothing does not stop a retry from before it
/// being answered: from its receipt, or, when the receipt cannot be read,
/// from the events, which are all still there.
#[test]
fn a_retry_from_before_a_snapshot_that_deleted_nothing_is_answered_as_before() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    store.set_snapshot_every(4);
    register(&mut store);
    let command = |id: &str| Command::SessionRegister {
        session_id: id.into(),
        workspace_id: "workspace".into(),
        parent: None,
        headless: false,
    };
    let kept = execute(&mut store, "kept", command("kept"), 1);
    let broken = execute(&mut store, "broken", command("broken"), 1);
    register_others(&mut store, 12);
    drop(store);
    let (Some(before_seq), Some(1..)) = settlement_of(&database, "broken") else {
        panic!("the receipt keeps its settlement");
    };
    let snapshot: i64 = database
        .connection()
        .query_row("SELECT max(seq) FROM snapshots", [], |row| row.get(0))
        .unwrap();
    assert!(snapshot > before_seq, "{snapshot} {before_seq}");
    break_outcome(&database, "broken");
    let mut store = Store::open(&database.path()).unwrap();
    for (id, original) in [("kept", kept), ("broken", broken)] {
        let retry = store.execute(id, &command(id), &command(id), 2).unwrap();
        assert!(retry.replayed, "{id}: {retry:?}");
        assert_eq!(retry.outcome, original, "{id}");
    }
}

/// A receipt only answers a retry of its own request. One this build cannot
/// read (written by another version, or damaged) leaves the store opening
/// with its history, and only that request's retry is settled.
#[test]
fn a_receipt_this_build_cannot_read_is_skipped_and_only_its_request_is_settled() {
    for (corrupt, settled) in [
        (
            "UPDATE receipts SET outcome_json = '{broken' WHERE request_id = 'session-registration'",
            true,
        ),
        (
            r#"UPDATE receipts SET command_json = '{"op":"a_command_from_a_newer_build"}' WHERE request_id = 'session-registration'"#,
            false,
        ),
    ] {
        let database = Database::new();
        {
            let mut store = Store::open(&database.path()).unwrap();
            register(&mut store);
        }
        database.connection().execute_batch(corrupt).unwrap();
        let mut store = Store::open(&database.path()).expect("the store opens");
        assert!(
            store.state().sessions().contains_key("session"),
            "{corrupt}"
        );
        let command = Command::SessionRegister {
            session_id: "session".into(),
            workspace_id: "workspace".into(),
            parent: None,
            headless: false,
        };
        let replayed = store.replay("session-registration", &command, 1).unwrap();
        match replayed.map(|execution| (execution.replayed, execution.outcome)) {
            Some((true, Outcome::Session { session })) if settled => {
                assert_eq!(session.session_id, "session");
            }
            Some((false, Outcome::Error { code, message })) if !settled => {
                assert_eq!(code, "receipt_unreadable", "{corrupt}");
                assert!(message.contains("not run again"), "{message}");
                assert!(!message.contains("new request ID"), "{message}");
            }
            other => panic!("{corrupt}: {other:?}"),
        }
        let workspace = Command::WorkspaceRegister {
            workspace_id: "workspace".into(),
            root: "/test-workspace".into(),
        };
        let other = store
            .replay("workspace-registration", &workspace, 1)
            .unwrap();
        assert!(other.is_some_and(|execution| execution.replayed));
    }
}

#[test]
fn unsupported_schema_is_rejected_and_wal_is_enabled() {
    let database = Database::new();
    {
        let mut store = Store::open(&database.path()).unwrap();
        assert_eq!(store.state().generation(), 1);
        let mode: String = database
            .connection()
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        database
            .connection()
            .execute_batch(
                "CREATE TRIGGER require_full BEFORE INSERT ON receipts
             WHEN (SELECT synchronous FROM pragma_synchronous) != 2
             BEGIN SELECT RAISE(ABORT, 'writer connection is not synchronous FULL'); END;",
            )
            .unwrap();
        register(&mut store);
    }
    database
        .connection()
        .execute_batch("PRAGMA user_version = 999")
        .unwrap();
    open_fails_without_appending(&database.path());
}

#[test]
fn a_recap_of_the_largest_valid_notes_still_fits_one_frame() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    for index in 0..20 {
        let paths: Vec<String> = (0..8)
            .map(|n| format!("{}/{index:02}{n}", "d".repeat(500)))
            .collect();
        let command = Command::Remember {
            workspace_id: "workspace".into(),
            author: None,
            text: "n".repeat(400),
            paths,
            symbol: None,
            tags: Vec::new(),
        };
        let outcome = store
            .execute(&format!("note-{index}"), &command, &command, 10)
            .unwrap()
            .outcome;
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    }
    let command = Command::Recap {
        workspace_id: "workspace".into(),
        tag: None,
        since: None,
    };
    let outcome = store
        .execute("read", &command, &command, 20)
        .unwrap()
        .outcome;
    let bytes = serde_json::to_vec(&outcome).unwrap().len();
    assert!(bytes <= 48 * 1024 + 64, "{bytes}");
    let Outcome::Recap { recap } = outcome else {
        panic!()
    };
    assert!(recap.omitted_items > 0, "what was left out is counted");
    assert!(!recap.notes.is_empty());
}

#[test]
fn a_store_written_before_the_branch_namespace_choice_still_opens() {
    let database = Database::new();
    let enable = Command::RemoteEnable {
        workspace_id: "workspace".into(),
        remote: "origin".into(),
        participant: "a".repeat(32),
        name: "Alice".into(),
        share_task: false,
        publish_as_branch: true,
        share_messages: false,
    };
    {
        let mut store = Store::open(&database.path()).unwrap();
        register(&mut store);
        let outcome = execute(&mut store, "enable", enable, 1);
        assert!(matches!(outcome, Outcome::RemoteLink { ref link } if link.publish_as_branch));
    }
    database
        .connection()
        .execute_batch(
            "UPDATE events SET event_json = json_remove(event_json, '$.link.publish_as_branch');
             UPDATE receipts SET command_json = json_remove(command_json, '$.publish_as_branch'),
                                 outcome_json = json_remove(outcome_json, '$.link.publish_as_branch')
              WHERE request_id = 'enable';",
        )
        .unwrap();
    let text: String = database
        .connection()
        .query_row("SELECT group_concat(event_json) FROM events", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(!text.contains("publish_as_branch"), "{text}");
    let mut store = Store::open(&database.path()).expect("an old store opens");
    let link = &store.state().remote_links()["workspace"];
    assert!(
        !link.publish_as_branch,
        "an old link publishes where it did"
    );
    assert!(link.enabled);
    let old = Command::RemoteEnable {
        workspace_id: "workspace".into(),
        remote: "origin".into(),
        participant: "a".repeat(32),
        name: "Alice".into(),
        share_task: false,
        publish_as_branch: false,
        share_messages: false,
    };
    let outcome = execute(&mut store, "enable", old, 2);
    assert!(matches!(outcome, Outcome::RemoteLink { ref link } if !link.publish_as_branch));
    let fresh = Database::new();
    let mut store = Store::open(&fresh.path()).unwrap();
    register(&mut store);
    let plain = Command::RemoteEnable {
        workspace_id: "workspace".into(),
        remote: "origin".into(),
        participant: "a".repeat(32),
        name: "Alice".into(),
        share_task: false,
        publish_as_branch: false,
        share_messages: false,
    };
    execute(&mut store, "plain", plain, 1);
    drop(store);
    let text: String = fresh
        .connection()
        .query_row(
            "SELECT group_concat(event_json) || (SELECT group_concat(command_json || outcome_json) FROM receipts) FROM events",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!text.contains("publish_as_branch"), "{text}");
}

#[test]
fn a_store_written_before_publication_payloads_were_kept_still_opens() {
    let database = Database::new();
    drop(Store::open(&database.path()).unwrap());
    let connection = rusqlite::Connection::open(database.path()).unwrap();
    connection
        .execute(
            "INSERT INTO receipts(request_id, command_json, outcome_json) VALUES (?1, ?2, ?3)",
            [
                "old-published",
                r#"{"op":"remote_published","workspace_id":"workspace","sequence":1,"signature":"abc"}"#,
                r#"{"type":"remote_disabled","workspace_id":"workspace"}"#,
            ],
        )
        .unwrap();
    drop(connection);
    Store::open(&database.path()).expect("a store from the previous build opens");
}

/// Golden stores: the state files of both coordinators at the end of
/// `scripts/demo-two-developers.sh`, written by release 0.1.0 (`VACUUM INTO`
/// after the run, so each is one file). Every later build must open them:
/// removing an event variant, renaming one, or making a field required that
/// an older event lacks fails here. To add a newer release's stores, run the
/// demonstration with its cleanup copying `*-state/state.sqlite3`, and add a
/// directory; never replace these.
#[test]
fn stores_written_by_earlier_releases_still_open() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut opened = 0;
    let mut refused = 0;
    for release in fs::read_dir(&fixtures).unwrap() {
        let release = release.unwrap().path();
        if !release.is_dir() {
            continue;
        }
        let dir_name = release.file_name().unwrap().to_str().unwrap();
        let Some(version_str) = dir_name.strip_prefix("store-") else {
            continue;
        };
        let parts: Vec<u64> = version_str
            .split('.')
            .map(|part| part.parse().unwrap())
            .collect();
        let release_tuple = (parts[0], parts[1], parts[2]);
        for file in fs::read_dir(&release).unwrap() {
            let file = file.unwrap().path();
            if file.extension().is_none_or(|e| e != "sqlite3") {
                continue;
            }
            let database = Database::new();
            fs::copy(&file, database.path()).unwrap();
            if release_tuple >= (0, 53, 0) {
                let before = event_count(&database.connection());
                let store = Store::open(&database.path())
                    .unwrap_or_else(|e| panic!("{} no longer opens: {e}", file.display()));
                let state = store.state();
                assert!(
                    !state.workspaces().is_empty() && !state.sessions().is_empty(),
                    "{}: its history was not replayed",
                    file.display()
                );
                assert!(before > 0);
                drop(store);
                assert_eq!(newest_writer(&database), env!("CARGO_PKG_VERSION"));
                let expected_oldest = if release_tuple < (0, 55, 0) {
                    "unknown, before 0.55"
                } else {
                    version_str
                };
                assert_eq!(
                    oldest_writer(&database),
                    expected_oldest,
                    "{}",
                    file.display()
                );
                opened += 1;
            } else {
                let before_bytes = fs::read(database.path()).unwrap();
                let error = Store::open(&database.path())
                    .err()
                    .unwrap_or_else(|| panic!("{} (< 0.53.0) should be refused", file.display()))
                    .to_string();
                assert!(
                    error.contains("LangSpan >= 0.53.0"),
                    "{}: unexpected refusal: {error}",
                    file.display()
                );
                assert_eq!(
                    fs::read(database.path()).unwrap(),
                    before_bytes,
                    "{}: refused store was modified",
                    file.display()
                );
                refused += 1;
            }
        }
    }
    assert!(
        opened >= 4,
        "expected >= 0.53.0 golden stores, got {opened}"
    );
    assert!(
        refused >= 10,
        "expected < 0.53.0 golden stores, got {refused}"
    );
}

#[test]
fn a_check_command_recorded_before_redaction_is_redacted_when_shown() {
    let database = Database::new();
    let token = format!("ghp_{}", "aB3".repeat(12));
    let record = Command::RecordCheck {
        workspace_id: "workspace".into(),
        name: "deploy".into(),
        command: format!("./deploy-test --token {token}"),
        tree_oid: "a".repeat(40),
        head_oid: None,
        inputs: Vec::new(),
        result: langspan_core::CheckResult::Passed {},
        duration_ms: 5,
        symbol_findings: None,
        report: None,
        tests: None,
        rerun: None,
        writes_before: None,
        command_id: None,
    };
    {
        let mut store = Store::open(&database.path()).unwrap();
        register(&mut store);
        execute(&mut store, "old-check", record.clone(), 1);
    }
    let stored: String = database
        .connection()
        .query_row(
            "SELECT event_json FROM events
             WHERE json_extract(event_json, '$.type') = 'check_recorded'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(stored.contains(&token), "the fixture holds the old form");

    let mut store = Store::open(&database.path()).unwrap();
    let status = Command::CheckStatus {
        workspace_id: "workspace".into(),
        tree_oid: None,
    };
    let events = Command::Events {
        after: 0,
        limit: 1000,
    };
    let replayed = store.replay("old-check", &record, 2).unwrap().unwrap();
    let shown = [
        serde_json::to_string(&execute(&mut store, "read", status, 2)).unwrap(),
        serde_json::to_string(&execute(&mut store, "read", events, 2)).unwrap(),
        serde_json::to_string(&execute(&mut store, "read", Command::Dashboard, 2)).unwrap(),
        serde_json::to_string(&replayed.outcome).unwrap(),
    ];
    for shown in &shown {
        assert!(!shown.contains(&token), "{shown}");
    }
    assert!(
        shown[0].contains("./deploy-test --token [redacted]"),
        "the program is still named: {}",
        shown[0]
    );
}

fn old_check(command: String) -> Command {
    Command::RecordCheck {
        workspace_id: "workspace".into(),
        name: "deploy".into(),
        command,
        tree_oid: "a".repeat(40),
        head_oid: None,
        inputs: Vec::new(),
        result: langspan_core::CheckResult::Passed {},
        duration_ms: 5,
        symbol_findings: None,
        report: None,
        tests: None,
        rerun: None,
        writes_before: None,
        command_id: None,
    }
}

/// A command an earlier build accepted, 511 of the 512 bytes allowed, that
/// unbounded redaction lengthens to 520.
fn near_the_limit() -> String {
    let command = format!("{} --token x", "a".repeat(501));
    assert_eq!(command.len(), 511);
    command
}

#[test]
fn a_check_command_near_the_limit_recorded_before_redaction_still_opens() {
    let database = Database::new();
    {
        let mut store = Store::open(&database.path()).unwrap();
        register(&mut store);
        execute(&mut store, "old-check", old_check(near_the_limit()), 1);
    }
    let mut store = Store::open(&database.path()).expect("an older store still opens");
    let status = Command::CheckStatus {
        workspace_id: "workspace".into(),
        tree_oid: None,
    };
    let shown = serde_json::to_string(&execute(&mut store, "read", status, 2)).unwrap();
    assert!(!shown.contains("--token x"), "{shown}");
    assert!(shown.contains("[redacted]"), "{shown}");
}

#[test]
fn a_check_recorded_before_redaction_is_answered_when_retried_after_upgrade() {
    for command in [
        format!("./deploy-test --token ghp_{}", "aB3".repeat(12)),
        near_the_limit(),
    ] {
        let database = Database::new();
        let record = old_check(command);
        let first = {
            let mut store = Store::open(&database.path()).unwrap();
            register(&mut store);
            execute(&mut store, "old-check", record.clone(), 1)
        };
        let Outcome::CheckRecorded { check } = first else {
            panic!("{first:?}")
        };
        let mut retry = record.clone();
        langspan::text::redact::redact_command(&mut retry);
        let mut store = Store::open(&database.path()).unwrap();
        let replayed = store.replay("old-check", &retry, 2).unwrap().unwrap();
        let Outcome::CheckRecorded { check: answered } = &replayed.outcome else {
            panic!(
                "the retry is answered from its record: {:?}",
                replayed.outcome
            )
        };
        assert_eq!(answered.check_id, check.check_id);
        assert!(!answered.command.contains("--token x"), "{answered:?}");
        assert!(!answered.command.contains("ghp_"), "{answered:?}");
    }
}

/// A long-running daemon's generation holds more events than `today` reads:
/// the summary still finds the generation's clock anchor, behind the newest
/// `TODAY_EVENTS`, and dates what it reads by it.
#[test]
fn today_finds_the_anchor_behind_a_hundred_thousand_events_of_one_generation() {
    use langspan_core::{Event, TODAY_EVENTS};
    const EVENTS: usize = 100_000;
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    register(&mut store);
    let generation = store.state().generation();
    let mut connection = database.connection();
    let anchor: String = connection
        .query_row(
            "SELECT event_json FROM events WHERE event_json LIKE '%clock_anchored%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let Event::ClockAnchored { anchor } = serde_json::from_str::<Event>(&anchor).unwrap() else {
        panic!("not an anchor: {anchor}");
    };
    let transaction = connection.transaction().unwrap();
    {
        let mut insert = transaction
            .prepare("INSERT INTO events (event_json) VALUES (?1)")
            .unwrap();
        for index in 0..EVENTS {
            let event = Event::SessionPrompted {
                session_id: "session".into(),
                summary: "work on the parser".into(),
                line_digests: Vec::new(),
                at_ms: anchor.clock_ms + index as u64,
                generation,
            };
            insert
                .execute([serde_json::to_string(&event).unwrap()])
                .unwrap();
        }
    }
    transaction.commit().unwrap();
    let started = std::time::Instant::now();
    let Outcome::Today { today } = store
        .today(
            Some("workspace"),
            anchor.wall_ms,
            anchor.wall_ms + EVENTS as u64,
            anchor.clock_ms + EVENTS as u64,
        )
        .unwrap()
    else {
        panic!("not a summary");
    };
    eprintln!(
        "today over {EVENTS} events of one generation: {:?}",
        started.elapsed()
    );
    assert_eq!(today.undated, 0, "the anchor was found: {today:?}");
    assert_eq!(today.sessions.len(), 1, "{today:?}");
    assert_eq!(today.sessions[0].prompts as usize, TODAY_EVENTS);
    assert!(today.truncated, "older prompts of the window were not read");
}

/// Whether the store writes a receipt for each command and answers a retry
/// from it, as the routing in `Store::execute` and `Store::replay` decides
/// (issue #371). Real SQLite: whether a receipt is stored is persistence.
#[test]
fn store_records_and_replays_each_command_by_its_route() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with("-command-v10.json"))
        .collect();
    files.sort();
    let mut commands: Vec<(String, Command)> = files
        .iter()
        .map(|file| {
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap();
            let op = value["command"]["op"].as_str().unwrap().to_string();
            (
                op,
                serde_json::from_value(value["command"].clone()).unwrap(),
            )
        })
        .collect();
    let apply = r#"{"op":"workspace_remove","workspace_id":"app","apply":true}"#;
    commands.push((
        "workspace_remove apply".into(),
        serde_json::from_str(apply).unwrap(),
    ));
    let unrecorded = [
        "status",
        "dashboard",
        "status_line",
        "state_summary",
        "task_list",
        "swarm_get",
        "remote_outbox",
        "check_status",
        "flaky_tests",
        "landing_readiness",
        "turn_queue",
        "workspace_list",
        "workspace_remove",
        "recap",
        "trails",
        "policy",
        "holders",
        "recall",
        "decisions",
        "events",
        "today",
        "git_trouble",
        "collisions",
        "collision_resolve",
        "report",
        "count",
        "usage",
        "history",
        "status_records",
        "changes",
        "remote_sent",
        "compact",
        "show_message",
        "message_status",
        "session_seen",
        "between_steps",
        "observe_note_anchors",
    ];
    for (index, (op, command)) in commands.iter().enumerate() {
        let id = format!("route-{index}");
        let first = store.execute(&id, command, command, 1);
        assert!(first.is_ok(), "{op}: {:?}", first.err());
        let receipts: i64 = database
            .connection()
            .query_row(
                "SELECT count(*) FROM receipts WHERE request_id = ?1",
                [&id],
                |row| row.get(0),
            )
            .unwrap();
        let recorded = !unrecorded.contains(&op.as_str());
        assert_eq!(receipts, i64::from(recorded), "{op}");
        let second = store.execute(&id, command, command, 2);
        if op == "version" {
            // The daemon answers it before the store; the store records it
            // but never looks the receipt up, so a retry here collides.
            assert!(second.is_err(), "{op}");
        } else {
            assert_eq!(second.unwrap().replayed, recorded, "{op}");
        }
    }
}

/// Review 4725756607 (issue #581): a report queued behind another is read
/// from a snapshot opened after it was asked, so its window ends when that
/// snapshot was taken, not when the owner queued it. Otherwise events
/// committed while it waited are read, and settle refusals, yet fall
/// outside the window and every edit count. The store and the reader share
/// one real SQLite file in WAL mode, because the reader's snapshot is the
/// subject.
#[test]
fn a_queued_report_ends_its_window_at_its_reads_snapshot() {
    let database = Database::new();
    let mut store = Store::open(&database.path()).unwrap();
    let mut reader = langspan::store::ReportReader::open(&database.path()).unwrap();
    let asked_ms = langspan::store::wall_now_ms();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let written_ms = langspan::store::wall_now_ms();
    register(&mut store);
    let Outcome::Report { report } = reader.report("workspace", 0, asked_ms).unwrap() else {
        panic!("no report");
    };
    assert!(
        report.window.to_ms >= written_ms,
        "the window ends at {} before the writes it read, at {written_ms}",
        report.window.to_ms
    );
    assert_eq!(report.sessions.len(), 1, "{report:?}");
}

fn oldest_writer(database: &Database) -> String {
    database
        .connection()
        .query_row("SELECT version FROM oldest_writer", [], |row| row.get(0))
        .unwrap()
}

fn seed_v4_store_sql(path: &Path, newest: Option<&str>, events: &[&str]) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE events (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            event_json TEXT NOT NULL,
            recorded_at_ms INTEGER,
            digest TEXT
         );
         CREATE TABLE receipts (
            request_id TEXT PRIMARY KEY NOT NULL,
            command_json TEXT NOT NULL,
            outcome_json TEXT NOT NULL,
            recorded_at_ms INTEGER
         );
         CREATE TABLE git_snapshots (
            workspace_id TEXT PRIMARY KEY NOT NULL,
            snapshot_json TEXT NOT NULL,
            summary_json TEXT NOT NULL
         );
         CREATE TABLE snapshots (
            seq INTEGER PRIMARY KEY NOT NULL,
            state_json TEXT NOT NULL,
            cutoff_ms INTEGER NOT NULL,
            created_at_ms INTEGER NOT NULL
         );
         CREATE TABLE chain_gaps (
            seq INTEGER PRIMARY KEY NOT NULL,
            from_digest TEXT NOT NULL,
            digest TEXT NOT NULL
         );
         PRAGMA user_version = 4;",
    )
    .unwrap();
    if let Some(version) = newest {
        conn.execute_batch(
            "CREATE TABLE newest_writer (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                version TEXT NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO newest_writer (id, version) VALUES (1, ?1)",
            [version],
        )
        .unwrap();
    }
    let mut prev = langspan::store::chain::GENESIS.to_string();
    for event in events {
        let digest = langspan::store::chain::link(&prev, event);
        conn.execute(
            "INSERT INTO events (event_json, recorded_at_ms, digest) VALUES (?1, 1000, ?2)",
            rusqlite::params![event, digest],
        )
        .unwrap();
        prev = digest;
    }
}

fn assert_upgrade_floor_refusal(error: &str, expected_writer: &str, path: &Path) {
    assert!(!error.contains('\n'), "expected single-line error: {error}");
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state.sqlite3");
    let wal = format!("{name}-wal");
    let shm = format!("{name}-shm");
    for forbidden in ["store directory", "state directory", "state dir"] {
        assert!(
            !error.contains(forbidden),
            "refusal must not tell users to move the whole {forbidden}: {error}"
        );
    }
    if let Some(parent) = path.parent() {
        let dir = parent.display().to_string();
        assert!(
            error.contains(&dir),
            "expected state directory path {dir:?} in refusal: {error}"
        );
    }
    for needle in [
        expected_writer,
        "LangSpan >= 0.53.0",
        "stop the daemon",
        &path.display().to_string(),
        &wal,
        &shm,
        "aside",
        "restart",
    ] {
        assert!(
            error.contains(needle),
            "expected {needle:?} in refusal: {error}"
        );
    }
}

#[test]
fn a_store_last_written_before_0_53_is_refused_untouched() {
    for version in ["0.52.0", "0.52.9"] {
        let database = Database::new();
        let path = database.path();
        seed_v4_store_sql(
            &path,
            Some(version),
            &[r#"{"type":"booted","generation":1}"#],
        );
        let before = fs::read(&path).unwrap();
        let error = Store::open(&path)
            .err()
            .expect("pre-0.53.0 store must be refused")
            .to_string();
        assert_upgrade_floor_refusal(&error, &format!("LangSpan {version}"), &path);
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "refused {version} store was modified"
        );
        assert!(!database.directory.join("state.sqlite-wal").exists());
        assert!(!database.directory.join("state.sqlite-shm").exists());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let base = support::scratch_dir("langspan-floor-daemon");
        let state_dir = base.join("state");
        support::private_dir(&state_dir);
        let store_path = state_dir.join("state.sqlite3");
        seed_v4_store_sql(
            &store_path,
            Some("0.52.0"),
            &[r#"{"type":"booted","generation":1}"#],
        );
        fs::set_permissions(&store_path, fs::Permissions::from_mode(0o600)).unwrap();
        let before = fs::read(&store_path).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(&state_dir)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("open coordination store:"),
            "expected normal open-failure path: {stderr}"
        );
        assert_upgrade_floor_refusal(stderr.trim(), "LangSpan 0.52.0", &store_path);
        assert_eq!(fs::read(&store_path).unwrap(), before);
        let _ = fs::remove_dir_all(&base);
    }
}

#[test]
fn a_store_without_newest_writer_or_below_schema_4_is_refused_untouched() {
    let no_table = Database::new();
    seed_v4_store_sql(
        &no_table.path(),
        None,
        &[r#"{"type":"booted","generation":1}"#],
    );
    let before = fs::read(no_table.path()).unwrap();
    let error = Store::open(&no_table.path())
        .err()
        .expect("store without newest_writer table must be refused")
        .to_string();
    assert_upgrade_floor_refusal(&error, "LangSpan < 0.6.0", &no_table.path());
    assert_eq!(fs::read(no_table.path()).unwrap(), before);

    let empty_table = Database::new();
    seed_v4_store_sql(
        &empty_table.path(),
        Some("0.53.0"),
        &[r#"{"type":"booted","generation":1}"#],
    );
    empty_table
        .connection()
        .execute("DELETE FROM newest_writer", [])
        .unwrap();
    let before = fs::read(empty_table.path()).unwrap();
    let error = Store::open(&empty_table.path())
        .err()
        .expect("store with empty newest_writer table must be refused")
        .to_string();
    assert_upgrade_floor_refusal(&error, "LangSpan < 0.6.0", &empty_table.path());
    assert_eq!(fs::read(empty_table.path()).unwrap(), before);

    let schema_v3 = Database::new();
    {
        let conn = Connection::open(schema_v3.path()).unwrap();
        conn.execute_batch(
            "CREATE TABLE events (seq INTEGER PRIMARY KEY AUTOINCREMENT, event_json TEXT NOT NULL);
             CREATE TABLE receipts (request_id TEXT PRIMARY KEY NOT NULL, command_json TEXT NOT NULL, outcome_json TEXT NOT NULL);
             CREATE TABLE git_snapshots (workspace_id TEXT PRIMARY KEY NOT NULL, snapshot_json TEXT NOT NULL, summary_json TEXT NOT NULL);
             INSERT INTO events(event_json) VALUES ('{\"type\":\"booted\",\"generation\":1}');
             PRAGMA user_version = 3;",
        )
        .unwrap();
    }
    let before = fs::read(schema_v3.path()).unwrap();
    let error = Store::open(&schema_v3.path())
        .err()
        .expect("schema v3 store must be refused")
        .to_string();
    assert_upgrade_floor_refusal(&error, "LangSpan < 0.2.0", &schema_v3.path());
    assert!(error.contains("schema version 3"), "{error}");
    assert_eq!(fs::read(schema_v3.path()).unwrap(), before);
}

#[test]
fn a_0_53_0_store_opens_and_records_unknown_oldest_writer() {
    let database = Database::new();
    seed_v4_store_sql(
        &database.path(),
        Some("0.53.0"),
        &[r#"{"type":"booted","generation":1}"#],
    );
    let store = Store::open(&database.path()).expect("0.53.0 store opens");
    assert_eq!(store.state().generation(), 2);
    drop(store);
    assert_eq!(newest_writer(&database), env!("CARGO_PKG_VERSION"));
    assert_eq!(oldest_writer(&database), "unknown, before 0.55");

    let reopened = Store::open(&database.path()).expect("reopen after recording oldest_writer");
    assert_eq!(reopened.state().generation(), 3);
    drop(reopened);
    assert_eq!(oldest_writer(&database), "unknown, before 0.55");
}

#[test]
fn a_fresh_store_records_current_version_as_oldest_writer() {
    let database = Database::new();
    let store = Store::open(&database.path()).unwrap();
    assert_eq!(store.state().generation(), 1);
    drop(store);
    assert_eq!(newest_writer(&database), env!("CARGO_PKG_VERSION"));
    assert_eq!(oldest_writer(&database), env!("CARGO_PKG_VERSION"));

    #[cfg(unix)]
    {
        let base = support::scratch_dir("langspan-oldest-doctor");
        let state_dir = base.join("state");
        support::private_dir(&state_dir);
        let store = Store::open(&state_dir.join("state.sqlite3")).unwrap();
        drop(store);
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
        command.env("LANGSPAN_AUTOSTART", "off");
        support::in_home(&mut command, &base.join("home"));
        let output = command
            .args(["doctor", "--json", "--state-dir"])
            .arg(&state_dir)
            .output()
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let found = json["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["detail"].as_str())
            .find(|detail| detail.starts_with("Store writers:"));
        let expected = format!(
            "Store writers: oldest {}, newest {}.",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(found, Some(expected.as_str()), "{json}");
        let _ = fs::remove_dir_all(&base);
    }
}

#[test]
fn a_0_53_0_store_with_a_legacy_shaped_event_opens_and_replays() {
    let database = Database::new();
    let legacy_events = [
        r#"{"type":"booted","generation":1}"#,
        r#"{"type":"workspace_registered","workspace":{"workspace_id":"work","root":"/work"}}"#,
        r#"{"type":"session_registered","session":{"session_id":"alice","workspace_id":"work","generation":1}}"#,
        r#"{"type":"session_registered","session":{"session_id":"bob","workspace_id":"work","generation":1}}"#,
        r#"{"type":"message_sent","message":{"message_id":"msg-legacy-1","workspace_id":"work","from":"alice","to":{"kind":"session","session_id":"bob"},"text":"legacy message without at_ms or generation","paths":["src/lib.rs"]}}"#,
    ];
    seed_v4_store_sql(&database.path(), Some("0.53.0"), &legacy_events);
    let store = Store::open(&database.path()).expect("0.53.0 store with legacy event opens");
    assert!(store.state().workspaces().contains_key("work"));
    assert!(store.state().sessions().contains_key("alice"));
    assert!(store.state().sessions().contains_key("bob"));
    let messages = store
        .state()
        .messages()
        .get("work")
        .expect("workspace messages replayed");
    assert!(
        messages.iter().any(|msg| msg.message_id == "msg-legacy-1"
            && msg.text == "legacy message without at_ms or generation"),
        "{messages:?}"
    );
    drop(store);
    assert_eq!(oldest_writer(&database), "unknown, before 0.55");
}

#[test]
fn wal_mode_floor_check_preserves_refused_wal_and_reads_uncheckpointed_upgrade() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-0.52.0/alice.sqlite3");

    let work_refuse = support::scratch_dir("langspan-b1-work-refuse");
    let refuse_base = support::scratch_dir("langspan-b1-refuse");
    let refuse_dir = refuse_base.join("state");
    #[cfg(unix)]
    support::private_dir(&refuse_dir);
    #[cfg(not(unix))]
    fs::create_dir_all(&refuse_dir).unwrap();
    let work_db = work_refuse.join("state.sqlite3");
    fs::copy(&fixture, &work_db).unwrap();
    {
        let writer = Connection::open(&work_db).unwrap();
        let mode: String = writer
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .unwrap();
        assert!(mode.eq_ignore_ascii_case("wal"));
        writer
            .execute_batch("PRAGMA wal_autocheckpoint = 0;")
            .unwrap();
        writer
            .execute(
                "INSERT INTO events (event_json, recorded_at_ms, digest) VALUES (?1, 1000, NULL)",
                [r#"{"type":"booted","generation":999}"#],
            )
            .unwrap();
        let work_wal = work_refuse.join("state.sqlite3-wal");
        assert!(
            fs::metadata(&work_wal).unwrap().len() > 0,
            "uncheckpointed WAL must be non-empty"
        );
        fs::copy(&work_db, refuse_dir.join("state.sqlite3")).unwrap();
        fs::copy(&work_wal, refuse_dir.join("state.sqlite3-wal")).unwrap();
        let work_shm = work_refuse.join("state.sqlite3-shm");
        if work_shm.exists() {
            fs::copy(&work_shm, refuse_dir.join("state.sqlite3-shm")).unwrap();
        }
    }
    let _ = fs::remove_dir_all(&work_refuse);

    let refuse_db = refuse_dir.join("state.sqlite3");
    let refuse_wal = refuse_dir.join("state.sqlite3-wal");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&refuse_db, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&refuse_wal, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let before_db = fs::read(&refuse_db).unwrap();
    let before_wal = fs::read(&refuse_wal).unwrap();
    assert!(!before_wal.is_empty());

    let error = Store::open(&refuse_db)
        .err()
        .expect("0.52.0 WAL store must be refused")
        .to_string();
    assert_upgrade_floor_refusal(&error, "LangSpan 0.52.0", &refuse_db);
    assert!(
        fs::read(&refuse_db).unwrap() == before_db,
        "refused WAL store main file was modified"
    );
    assert!(
        refuse_wal.exists(),
        "refused WAL store -wal file was deleted"
    );
    assert!(
        fs::read(&refuse_wal).unwrap() == before_wal,
        "refused WAL store -wal file was modified"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let refuse_shm = refuse_dir.join("state.sqlite3-shm");
        if refuse_shm.exists() {
            fs::set_permissions(&refuse_shm, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(&refuse_dir)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_upgrade_floor_refusal(stderr.trim(), "LangSpan 0.52.0", &refuse_db);
        assert!(
            fs::read(&refuse_db).unwrap() == before_db,
            "daemon refusal modified main file"
        );
        assert!(refuse_wal.exists(), "daemon refusal deleted -wal file");
        assert!(
            fs::read(&refuse_wal).unwrap() == before_wal,
            "daemon refusal modified -wal file"
        );
    }
    let _ = fs::remove_dir_all(&refuse_base);

    let work_accept = support::scratch_dir("langspan-b1-work-accept");
    let accept_dir = support::scratch_dir("langspan-b1-accept");
    fs::create_dir_all(&work_accept).unwrap();
    fs::create_dir_all(&accept_dir).unwrap();
    let work_db = work_accept.join("state.sqlite3");
    fs::copy(&fixture, &work_db).unwrap();
    {
        let writer = Connection::open(&work_db).unwrap();
        let mode: String = writer
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .unwrap();
        assert!(mode.eq_ignore_ascii_case("wal"));
        writer
            .execute_batch("PRAGMA wal_autocheckpoint = 0;")
            .unwrap();
        writer
            .execute("UPDATE newest_writer SET version = '0.53.0'", [])
            .unwrap();
        let work_wal = work_accept.join("state.sqlite3-wal");
        assert!(fs::metadata(&work_wal).unwrap().len() > 0);
        fs::copy(&work_db, accept_dir.join("state.sqlite3")).unwrap();
        fs::copy(&work_wal, accept_dir.join("state.sqlite3-wal")).unwrap();
    }
    let _ = fs::remove_dir_all(&work_accept);

    let main_only_dir = support::scratch_dir("langspan-b1-main-only");
    fs::create_dir_all(&main_only_dir).unwrap();
    let main_only_db = main_only_dir.join("state.sqlite3");
    fs::copy(accept_dir.join("state.sqlite3"), &main_only_db).unwrap();
    let main_only_version: String = Connection::open(&main_only_db)
        .unwrap()
        .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        main_only_version, "0.52.0",
        "0.53.0 row must live ONLY in the uncheckpointed -wal"
    );
    let _ = fs::remove_dir_all(&main_only_dir);

    let accept_db = accept_dir.join("state.sqlite3");
    let store = Store::open(&accept_db)
        .expect("store whose 0.53.0 newest_writer is only in -wal must open");
    assert!(!store.state().workspaces().is_empty());
    drop(store);
    let conn = Connection::open(&accept_db).unwrap();
    let newest: String = conn
        .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
        .unwrap();
    let oldest: String = conn
        .query_row("SELECT version FROM oldest_writer", [], |row| row.get(0))
        .unwrap();
    assert_eq!(newest, env!("CARGO_PKG_VERSION"));
    assert_eq!(oldest, "unknown, before 0.55");
    drop(conn);
    let _ = fs::remove_dir_all(&accept_dir);
}

#[test]
fn a_zero_byte_store_file_initializes_as_a_fresh_store() {
    let database = Database::new();
    let path = database.path();
    fs::write(&path, b"").unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    let store = Store::open(&path).expect("0-byte state.sqlite3 must initialize cleanly");
    assert_eq!(store.state().generation(), 1);
    drop(store);
    assert_eq!(newest_writer(&database), env!("CARGO_PKG_VERSION"));
    assert_eq!(oldest_writer(&database), env!("CARGO_PKG_VERSION"));
}

#[test]
fn an_interrupted_0_53_upgrade_missing_digest_or_chain_gaps_is_refused_untouched() {
    let no_digest = Database::new();
    {
        let conn = Connection::open(no_digest.path()).unwrap();
        conn.execute_batch(
            "CREATE TABLE events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                event_json TEXT NOT NULL,
                recorded_at_ms INTEGER
             );
             CREATE TABLE receipts (
                request_id TEXT PRIMARY KEY NOT NULL,
                command_json TEXT NOT NULL,
                outcome_json TEXT NOT NULL,
                recorded_at_ms INTEGER
             );
             CREATE TABLE git_snapshots (
                workspace_id TEXT PRIMARY KEY NOT NULL,
                snapshot_json TEXT NOT NULL,
                summary_json TEXT NOT NULL
             );
             CREATE TABLE snapshots (
                seq INTEGER PRIMARY KEY NOT NULL,
                state_json TEXT NOT NULL,
                cutoff_ms INTEGER NOT NULL,
                created_at_ms INTEGER NOT NULL
             );
             CREATE TABLE newest_writer (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                version TEXT NOT NULL
             );
             INSERT INTO newest_writer (id, version) VALUES (1, '0.53.0');
             INSERT INTO events (event_json, recorded_at_ms) VALUES ('{\"type\":\"booted\",\"generation\":1}', 1000);
             PRAGMA user_version = 4;",
        )
        .unwrap();
    }
    let before = fs::read(no_digest.path()).unwrap();
    let error = Store::open(&no_digest.path())
        .err()
        .expect("store missing events.digest must be refused")
        .to_string();
    assert!(
        error.contains("upgrade to 0.53 did not finish"),
        "expected clear refusal naming interrupted upgrade: {error}"
    );
    assert!(error.contains("LangSpan 0.53.0"), "{error}");
    assert!(error.contains("LangSpan >= 0.53.0"), "{error}");
    assert_eq!(
        fs::read(no_digest.path()).unwrap(),
        before,
        "interrupted upgrade store without digest was modified"
    );

    let no_gaps = Database::new();
    seed_v4_store_sql(
        &no_gaps.path(),
        Some("0.54.0"),
        &[r#"{"type":"booted","generation":1}"#],
    );
    no_gaps
        .connection()
        .execute_batch("DROP TABLE chain_gaps;")
        .unwrap();
    let before = fs::read(no_gaps.path()).unwrap();
    let error = Store::open(&no_gaps.path())
        .err()
        .expect("store missing chain_gaps must be refused")
        .to_string();
    assert!(
        error.contains("upgrade to 0.53 did not finish"),
        "expected clear refusal naming interrupted upgrade: {error}"
    );
    assert!(error.contains("LangSpan 0.54.0"), "{error}");
    assert!(error.contains("LangSpan >= 0.53.0"), "{error}");
    assert_eq!(
        fs::read(no_gaps.path()).unwrap(),
        before,
        "interrupted upgrade store without chain_gaps was modified"
    );
}

#[test]
fn a_non_text_newest_writer_value_is_refused_as_unrecognized() {
    let blob_db = Database::new();
    seed_v4_store_sql(
        &blob_db.path(),
        Some("0.53.0"),
        &[r#"{"type":"booted","generation":1}"#],
    );
    blob_db
        .connection()
        .execute(
            "UPDATE newest_writer SET version = X'0102' WHERE id = 1",
            [],
        )
        .unwrap();
    let before = fs::read(blob_db.path()).unwrap();
    let error = Store::open(&blob_db.path())
        .err()
        .expect("blob newest_writer must be refused")
        .to_string();
    assert!(
        error.contains("an unrecognized LangSpan version"),
        "expected unrecognized version refusal, got: {error}"
    );
    assert!(error.contains("LangSpan >= 0.53.0"), "{error}");
    assert_eq!(fs::read(blob_db.path()).unwrap(), before);

    let int_db = Database::new();
    seed_v4_store_sql(
        &int_db.path(),
        None,
        &[r#"{"type":"booted","generation":1}"#],
    );
    int_db
        .connection()
        .execute_batch(
            "CREATE TABLE newest_writer (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL);
             INSERT INTO newest_writer (id, version) VALUES (1, 53);",
        )
        .unwrap();
    let before = fs::read(int_db.path()).unwrap();
    let error = Store::open(&int_db.path())
        .err()
        .expect("integer newest_writer must be refused")
        .to_string();
    assert!(
        error.contains("an unrecognized LangSpan version"),
        "expected unrecognized version refusal, got: {error}"
    );
    assert!(error.contains("LangSpan >= 0.53.0"), "{error}");
    assert_eq!(fs::read(int_db.path()).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn doctor_reports_below_floor_store_as_not_ok_without_modifying_it() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-0.52.0/alice.sqlite3");
    let base = support::scratch_dir("langspan-n3-doctor");
    let work_dir = base.join("work");
    let state_dir = base.join("state");
    fs::create_dir_all(&work_dir).unwrap();
    support::private_dir(&state_dir);
    let work_db = work_dir.join("state.sqlite3");
    fs::copy(&fixture, &work_db).unwrap();
    {
        let writer = Connection::open(&work_db).unwrap();
        let _: String = writer
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .unwrap();
        writer
            .execute_batch("PRAGMA wal_autocheckpoint = 0;")
            .unwrap();
        writer
            .execute(
                "INSERT INTO events (event_json, recorded_at_ms, digest) VALUES (?1, 1000, NULL)",
                [r#"{"type":"booted","generation":999}"#],
            )
            .unwrap();
        fs::copy(&work_db, state_dir.join("state.sqlite3")).unwrap();
        fs::copy(
            work_dir.join("state.sqlite3-wal"),
            state_dir.join("state.sqlite3-wal"),
        )
        .unwrap();
    }
    let store_path = state_dir.join("state.sqlite3");
    let wal_path = state_dir.join("state.sqlite3-wal");
    let before_db = fs::read(&store_path).unwrap();
    let before_wal = fs::read(&wal_path).unwrap();
    assert!(!before_wal.is_empty());

    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command.env("LANGSPAN_AUTOSTART", "off");
    support::in_home(&mut command, &base.join("home"));
    let output = command
        .args(["doctor", "--json", "--state-dir"])
        .arg(&state_dir)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let finding = json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| {
            item["detail"]
                .as_str()
                .is_some_and(|detail| detail.starts_with("Store writers:"))
        })
        .unwrap_or_else(|| panic!("expected Store writers finding in {json}"));
    assert_eq!(
        finding["ok"].as_bool(),
        Some(false),
        "below-floor store must be not-ok in doctor: {finding}"
    );
    let detail = finding["detail"].as_str().unwrap();
    assert_upgrade_floor_refusal(detail, "LangSpan 0.52.0", &store_path);
    assert!(fs::read(&store_path).unwrap() == before_db);
    assert!(fs::read(&wal_path).unwrap() == before_wal);
    let _ = fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn a_refused_wal_mode_store_without_sidecars_gains_none() {
    use std::os::unix::fs::PermissionsExt;
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-0.52.0/alice.sqlite3");
    let base = support::scratch_dir("langspan-refused-no-sidecars");
    let state_dir = base.join("state");
    support::private_dir(&state_dir);
    let store_path = state_dir.join("state.sqlite3");
    fs::copy(&fixture, &store_path).unwrap();
    fs::set_permissions(&store_path, fs::Permissions::from_mode(0o600)).unwrap();
    let mode: String = Connection::open(&store_path)
        .unwrap()
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    assert!(mode.eq_ignore_ascii_case("wal"));
    let wal = state_dir.join("state.sqlite3-wal");
    let shm = state_dir.join("state.sqlite3-shm");
    assert!(!wal.exists() && !shm.exists());
    let before = fs::read(&store_path).unwrap();

    let mut daemon = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    daemon.env("LANGSPAN_AUTOSTART", "off");
    support::in_home(&mut daemon, &base.join("home"));
    let output = daemon
        .args(["daemon", "--state-dir"])
        .arg(&state_dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_upgrade_floor_refusal(stderr.trim(), "LangSpan 0.52.0", &store_path);
    assert_eq!(fs::read(&store_path).unwrap(), before);
    assert!(!wal.exists(), "daemon refusal created -wal");
    assert!(!shm.exists(), "daemon refusal created -shm");

    let mut doctor = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    doctor.env("LANGSPAN_AUTOSTART", "off");
    support::in_home(&mut doctor, &base.join("home"));
    let output = doctor
        .args(["doctor", "--json", "--state-dir"])
        .arg(&state_dir)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let writers = json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| {
            item["detail"]
                .as_str()
                .is_some_and(|detail| detail.starts_with("Store writers:"))
        })
        .unwrap_or_else(|| panic!("expected Store writers finding in {json}"));
    assert_eq!(writers["ok"].as_bool(), Some(false), "{writers}");
    assert_eq!(fs::read(&store_path).unwrap(), before);
    assert!(!wal.exists(), "doctor created -wal");
    assert!(!shm.exists(), "doctor created -shm");
    let _ = fs::remove_dir_all(&base);
}
