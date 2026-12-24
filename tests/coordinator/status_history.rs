#![cfg(unix)]
//! `status` stays within one frame however much history the coordinator
//! holds, and `status --all` pages through every record of it.

use crate::support;

use langspan::{
    ipc::client,
    protocol::{MAX_FRAME_BYTES, Request, Response},
    store::Store,
};
use langspan_core::{
    Command, Event, FileKind, FileState, Landing, Lease, LeaseStatus, ObservedFile, Outcome,
    SourceOrigin, State, StatusRecord,
};
use rusqlite::{Connection, params};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

const SESSIONS: usize = 50;
const PER_SESSION: usize = 200;

struct Fixture {
    root: PathBuf,
    child: Option<Child>,
}

impl Fixture {
    fn new() -> Self {
        let root = support::scratch_dir("ls-st-hist");
        fs::create_dir(root.join("workspace")).unwrap();
        fs::create_dir(root.join("state")).unwrap();
        fs::set_permissions(root.join("state"), fs::Permissions::from_mode(0o700)).unwrap();
        Self { root, child: None }
    }

    fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }

    fn workspace(&self) -> String {
        fs::canonicalize(self.root.join("workspace"))
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    }

    /// A real store with 10,000 admissions a restart ended, across 50 sessions,
    /// written as the events the coordinator itself records, in one
    /// transaction so the fixture is quick to build.
    fn fill(&self) {
        let path = self.state_dir().join("state.sqlite3");
        let generation = {
            let mut store = Store::open(&path).unwrap();
            let register = |store: &mut Store, id: &str, command: Command| {
                let outcome = store.execute(id, &command, &command, 1).unwrap().outcome;
                assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
            };
            register(
                &mut store,
                "workspace",
                Command::WorkspaceRegister {
                    workspace_id: "w".into(),
                    root: self.workspace(),
                },
            );
            for session in 0..SESSIONS {
                let id = format!("session-{session:02}");
                register(
                    &mut store,
                    &format!("register-{id}"),
                    Command::SessionRegister {
                        session_id: id.clone(),
                        workspace_id: "w".into(),
                        parent: None,
                        headless: false,
                    },
                );
            }
            store.state().generation()
        };
        let mut connection = Connection::open(&path).unwrap();
        let transaction = connection.transaction().unwrap();
        for session in 0..SESSIONS {
            for edit in 0..PER_SESSION {
                let lease_id = format!("edit-{session:02}-{edit:04}");
                let granted = Event::LeaseGranted {
                    lease: Lease {
                        lease_id,
                        session_id: format!("session-{session:02}"),
                        workspace_id: "w".into(),
                        paths: vec![format!("src/module_{session:02}/file_{edit:04}.rs")],
                        generation,
                        expires_at_ms: 4_000_000_000_000,
                        status: LeaseStatus::Active,
                        operation: None,
                        base_unknown: Vec::new(),
                        regions: Vec::new(),
                        renamed_to: Vec::new(),
                        rebased: Vec::new(),
                        exclusive_files: false,
                    },
                };
                transaction
                    .execute(
                        "INSERT INTO events (event_json) VALUES (?1)",
                        params![serde_json::to_string(&granted).unwrap()],
                    )
                    .unwrap();
            }
        }
        transaction.commit().unwrap();
        drop(connection);
        for entry in fs::read_dir(self.state_dir()).unwrap() {
            fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    /// A real store holding 400 workspaces whose last scan failed: about
    /// 100 KiB of current state and no history, written as events.
    fn fill_scan_failures(&self) {
        let path = self.state_dir().join("state.sqlite3");
        {
            let mut store = Store::open(&path).unwrap();
            for index in 0..400 {
                let register = Command::WorkspaceRegister {
                    workspace_id: format!("worktree-{index:03}"),
                    root: self
                        .root
                        .join(format!("tree-{index:03}"))
                        .to_str()
                        .unwrap()
                        .into(),
                };
                let outcome = store
                    .execute(&format!("workspace-{index}"), &register, &register, 1)
                    .unwrap()
                    .outcome;
                assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
            }
        }
        let mut connection = Connection::open(&path).unwrap();
        let transaction = connection.transaction().unwrap();
        for index in 0..400 {
            let event = serde_json::json!({
                "type": "scan_failed",
                "failure": {
                    "workspace_id": format!("worktree-{index:03}"),
                    "detail": "x".repeat(200),
                    "at_ms": 1,
                    "generation": 0,
                },
            });
            transaction
                .execute(
                    "INSERT INTO events (event_json) VALUES (?1)",
                    params![event.to_string()],
                )
                .unwrap();
        }
        transaction.commit().unwrap();
        drop(connection);
        for entry in fs::read_dir(self.state_dir()).unwrap() {
            fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    fn start(&mut self) {
        self.child = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while client::call(&self.state_dir(), &request("ready", Command::Status)).is_err() {
            if let Some(status) = self.child.as_mut().unwrap().try_wait().unwrap() {
                let output = self.child.take().unwrap().wait_with_output().unwrap();
                panic!(
                    "daemon exited before readiness: {status}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn call(&self, id: &str, command: Command) -> Response {
        client::call(&self.state_dir(), &request(id, command)).unwrap()
    }

    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .arg("--state-dir")
            .arg(self.state_dir())
            .output()
            .unwrap();
        assert!(
            output.stdout.len() < MAX_FRAME_BYTES,
            "one CLI answer is larger than a frame"
        );
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8(output.stdout).unwrap(),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn session_end_audits_an_idle_session_across_daemon_restart() {
    let mut f = Fixture::new();
    let hour_ago = langspan::store::wall_now_ms() - 3_600_000;
    {
        let mut store = Store::open_with_wall_clock(
            &f.state_dir().join("state.sqlite3"),
            Box::new(move || hour_ago),
        )
        .unwrap();
        let then = store.state().clock_anchor().unwrap().clock_ms;
        for (id, command) in [
            (
                "workspace",
                Command::WorkspaceRegister {
                    workspace_id: "work".into(),
                    root: f.workspace(),
                },
            ),
            (
                "register",
                Command::SessionRegister {
                    session_id: "idle".into(),
                    workspace_id: "work".into(),
                    parent: None,
                    headless: false,
                },
            ),
        ] {
            let outcome = store.execute(id, &command, &command, then).unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        }
    }
    for entry in fs::read_dir(f.state_dir()).unwrap() {
        fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap();
    }
    f.start();
    let (code, reply) = f.cli(&[
        "session",
        "end",
        "idle",
        "--session",
        "codex.operator",
        "--request-id",
        "end-idle",
        "--json",
    ]);
    assert_eq!(code, 0, "{reply}");
    let (code, history) = f.cli(&["events", "--limit", "100", "--json"]);
    assert_eq!(code, 0, "{history}");
    let history: serde_json::Value = serde_json::from_str(&history).unwrap();
    assert!(
        history["outcome"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| {
                let event = &row["event"];
                event["type"] == "session_ended"
                    && event["session_id"] == "idle"
                    && event["ended_by"] == "codex.operator"
            })
    );
}

fn request(id: &str, command: Command) -> Request {
    Request::new(id, command)
}

fn frame_bytes(response: &Response) -> usize {
    serde_json::to_vec(response).unwrap().len() + 1
}

/// Two of the old sessions come back and each holds one open admission.
fn open_two(f: &Fixture) {
    for session in ["session-03", "session-41"] {
        assert!(matches!(
            f.call(
                &format!("again-{session}"),
                Command::SessionRegister {
                    session_id: session.into(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: false,
                },
            )
            .outcome,
            Outcome::Session { .. }
        ));
        let admitted = f.call(
            &format!("open-{session}"),
            Command::Admit {
                session_id: session.into(),
                paths: vec![format!("src/open_{session}.rs")],
                ttl_ms: 60_000,
            },
        );
        assert!(
            matches!(admitted.outcome, Outcome::Admitted { .. }),
            "{:?}",
            admitted.outcome
        );
    }
}

#[test]
fn status_answers_within_a_frame_after_ten_thousand_admissions_and_all_pages_through_them() {
    let mut f = Fixture::new();
    f.fill();
    f.start();
    open_two(&f);

    let response = f.call("read", Command::Status);
    assert!(frame_bytes(&response) < MAX_FRAME_BYTES);
    let Outcome::Status { state, summary } = &response.outcome else {
        panic!("status failed: {:?}", response.outcome);
    };
    let summary = summary
        .as_ref()
        .expect("a bounded status carries its summary");
    let mut open: Vec<_> = state.leases().keys().cloned().collect();
    open.sort();
    assert_eq!(open, ["open-session-03", "open-session-41"]);
    assert!(
        state
            .leases()
            .values()
            .all(|lease| lease.status == LeaseStatus::Active)
    );
    assert!(state.workspaces().contains_key("w"));
    assert!(state.sessions().contains_key("session-03"));
    assert!(state.sessions().contains_key("session-41"));
    let counted: u64 = summary.closed_admissions.values().sum::<u64>() + summary.other_closed;
    assert_eq!(counted, (SESSIONS * PER_SESSION) as u64);
    assert_eq!(summary.closed_admissions.get("session-03"), Some(&200));

    let (code, text) = f.cli(&["status"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("Admission open-session-03"), "{text}");
    assert!(!text.contains("edit-00-0000"), "{text}");
    assert!(text.contains("10000 lately closed admission(s)"), "{text}");
    let (code, json) = f.cli(&["status", "--json"]);
    assert_eq!(code, 0, "{json}");
    assert!(!json.contains("edit-00-0000"));

    let dashboard = f.call("read", Command::Dashboard);
    assert!(matches!(dashboard.outcome, Outcome::Dashboard { .. }));
    assert!(frame_bytes(&dashboard) < MAX_FRAME_BYTES);

    let mut whole = State::default();
    let mut after = None;
    let mut pages = 0;
    loop {
        let page = f.call(
            "read",
            Command::StatusRecords {
                after: after.clone(),
                page_bytes: None,
            },
        );
        assert!(frame_bytes(&page) < MAX_FRAME_BYTES);
        let Outcome::StatusRecords { records, next } = page.outcome else {
            panic!("status page failed: {:?}", page.outcome);
        };
        assert!(!records.is_empty() || next.is_none());
        for record in records {
            record.apply(&mut whole).unwrap();
        }
        pages += 1;
        assert!(pages < 1000, "paging does not end");
        match next {
            Some(cursor) => after = Some(cursor),
            None => break,
        }
    }
    assert!(pages > 1, "10,000 admissions cannot fit one page");
    assert_eq!(whole.leases().len(), SESSIONS * PER_SESSION + 2);
    assert_eq!(
        whole
            .leases()
            .values()
            .filter(|lease| lease.status == LeaseStatus::Invalidated)
            .count(),
        SESSIONS * PER_SESSION
    );
    assert_eq!(whole.sessions().len(), SESSIONS);
    assert!(whole.workspaces().contains_key("w"));

    let mut leases = 0;
    let mut after: Option<String> = None;
    loop {
        let mut args = vec!["status", "--all", "--json"];
        if let Some(cursor) = &after {
            args.extend(["--after", cursor.as_str()]);
        }
        let (code, json) = f.cli(&args);
        assert_eq!(code, 0, "{json}");
        let page: Response = serde_json::from_str(&json).unwrap();
        let Outcome::StatusRecords { records, next } = page.outcome else {
            panic!("status --all failed: {:?}", page.outcome);
        };
        leases += records
            .iter()
            .filter(|record| matches!(record, StatusRecord::Lease { .. }))
            .count();
        match next {
            Some(cursor) => after = Some(cursor),
            None => break,
        }
    }
    assert_eq!(leases, SESSIONS * PER_SESSION + 2);
}

/// Issue #888, with the operating system and the command line in it: a
/// real store whose live view, not its history, is larger than a frame.
#[test]
fn status_answers_when_the_live_view_alone_is_larger_than_a_frame() {
    let mut f = Fixture::new();
    f.fill_scan_failures();
    f.start();
    let (code, text) = f.cli(&["status"]);
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("response_too_large"), "{text}");
    let (code, json) = f.cli(&["status", "--json"]);
    assert_eq!(code, 0, "{json}");
    let response: Response = serde_json::from_str(&json).unwrap();
    let Outcome::Status { state, summary } = response.outcome else {
        panic!("status failed: {json}");
    };
    assert!(state.scan_failures().is_empty());
    let omitted = summary.unwrap().omitted;
    assert!(
        omitted.iter().any(|name| name == "scan_failures"),
        "{omitted:?}"
    );
}

/// An automatic check near the event-page budget (11 arguments of 1,024 bytes
/// with characters JSON escapes, ~22.6 KiB JSON) so that four workspaces
/// carrying it exceed a 48 KiB status view while each event stays readable.
fn largest_auto_check() -> Vec<String> {
    (0..11)
        .map(|index| format!("{index:02}{}", "\"\\".repeat(511)))
        .collect()
}

impl Fixture {
    /// One workspace (plus two sibling overflow workspaces for `auto_checks`),
    /// one session and one state entry larger than a frame: the session's 128
    /// known file versions with paths near their 512-byte limit, written in
    /// batches inside the event-page budget.
    fn fill_large(&self) {
        let path = self.state_dir().join("state.sqlite3");
        let generation = {
            let mut store = Store::open(&path).unwrap();
            let mut commands = vec![
                (
                    "workspace".to_owned(),
                    Command::WorkspaceRegister {
                        workspace_id: "w".into(),
                        root: self.workspace(),
                    },
                ),
                (
                    "register".to_owned(),
                    Command::SessionRegister {
                        session_id: "big".into(),
                        workspace_id: "w".into(),
                        parent: None,
                        headless: false,
                    },
                ),
            ];
            for extra in ["w-over-1", "w-over-2"] {
                let dir = self.root.join(extra);
                fs::create_dir_all(&dir).unwrap();
                commands.push((
                    format!("workspace-{extra}"),
                    Command::WorkspaceRegister {
                        workspace_id: extra.into(),
                        root: fs::canonicalize(dir).unwrap().to_str().unwrap().to_owned(),
                    },
                ));
            }
            for ws in ["w", "w-over-1", "w-over-2"] {
                commands.push((
                    format!("auto-check-{ws}"),
                    Command::AutoCheckEnable {
                        workspace_id: ws.into(),
                        name: "unit".into(),
                        argv: largest_auto_check(),
                        timeout_s: 60,
                        on_interface_change: None,
                    },
                ));
            }
            for (id, command) in commands {
                let outcome = store.execute(&id, &command, &command, 1).unwrap().outcome;
                assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
            }
            store.state().generation()
        };
        let mut connection = Connection::open(&path).unwrap();
        let transaction = connection.transaction().unwrap();
        for batch in 0..4 {
            let mut files: Vec<ObservedFile> = (0..32)
                .map(|index| ObservedFile {
                    path: format!("{}{batch}{index:02}.rs", "abcdefghi/".repeat(49)),
                    state: FileState::Present {
                        digest: format!("{:064}", batch * 32 + index),
                        kind: FileKind::Regular,
                    },
                })
                .collect();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let observed = Event::SourceObserved {
                session_id: "big".into(),
                files,
                origin: SourceOrigin::Read,
                at_ms: 2,
                generation,
            };
            transaction
                .execute(
                    "INSERT INTO events (event_json) VALUES (?1)",
                    params![serde_json::to_string(&observed).unwrap()],
                )
                .unwrap();
        }
        transaction.commit().unwrap();
        drop(connection);
        for entry in fs::read_dir(self.state_dir()).unwrap() {
            fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    /// Workspace `w`'s automatic check near the event-page budget plus 150
    /// recently prompted sessions (`last_ms` future-pinned inside
    /// `STATUS_RECENT_MS`), so the bounded view exceeds one 64 KiB frame and
    /// leaves out histories (`landings` and `workspace_git` included) while
    /// every committed event stays within the event-page budget.
    fn overflow(&self) {
        let path = self.state_dir().join("state.sqlite3");
        let generation = {
            let mut store = Store::open(&path).unwrap();
            let command = Command::AutoCheckEnable {
                workspace_id: "w".into(),
                name: "unit".into(),
                argv: largest_auto_check(),
                timeout_s: 60,
                on_interface_change: None,
            };
            let outcome = store
                .execute("overflow-w", &command, &command, 1)
                .unwrap()
                .outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
            store.state().generation()
        };
        let mut connection = Connection::open(&path).unwrap();
        let transaction = connection.transaction().unwrap();
        for index in 0..150 {
            let session_id = format!("crowd-{index:03}");
            let registered = Event::SessionRegistered {
                session: langspan_core::Session {
                    session_id: session_id.clone(),
                    last_contact_wall_ms: 0,
                    contact_origin_ms: None,
                    workspace_id: "w".into(),
                    generation,
                    parent: None,
                    headless: false,
                },
            };
            let prompted = Event::SessionPrompted {
                session_id,
                summary: "x".repeat(500),
                line_digests: Vec::new(),
                at_ms: 4_000_000_000_000,
                generation,
            };
            for event in [registered, prompted] {
                transaction
                    .execute(
                        "INSERT INTO events (event_json) VALUES (?1)",
                        params![serde_json::to_string(&event).unwrap()],
                    )
                    .unwrap();
            }
        }
        transaction.commit().unwrap();
        drop(connection);
        for entry in fs::read_dir(self.state_dir()).unwrap() {
            fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

#[test]
fn a_state_entry_larger_than_a_frame_is_read_whole_in_parts() {
    let mut f = Fixture::new();
    f.fill_large();
    f.start();

    let mut after = None;
    let mut pages = 0;
    loop {
        let page = f.call(
            "read",
            Command::StatusRecords {
                after: after.clone(),
                page_bytes: None,
            },
        );
        assert!(frame_bytes(&page) < MAX_FRAME_BYTES);
        let Outcome::StatusRecords { next, .. } = page.outcome else {
            panic!("status page failed: {:?}", page.outcome);
        };
        pages += 1;
        assert!(pages < 100, "paging does not end");
        match next {
            Some(cursor) => after = Some(cursor),
            None => break,
        }
    }

    let whole = client::full_state(&f.state_dir()).unwrap();
    assert_eq!(whole.auto_checks()["w"].argv, largest_auto_check());
    let known = &whole.activity()["big"].known;
    assert_eq!(known.len(), 128);
    assert!(known.iter().all(|version| version.path.len() > 490));

    let response = f.call("read", Command::Status);
    assert!(frame_bytes(&response) < MAX_FRAME_BYTES);
    let Outcome::Status { summary, .. } = &response.outcome else {
        panic!("status failed: {:?}", response.outcome);
    };
    let omitted = &summary.as_ref().unwrap().omitted;
    assert!(
        omitted.iter().any(|name| name == "auto_checks"),
        "{omitted:?}"
    );
}

#[test]
fn a_record_that_changes_while_its_parts_are_read_is_read_again_whole() {
    let f = Fixture::new();
    f.fill_large();
    let mut store = Store::open(&f.state_dir().join("state.sqlite3")).unwrap();
    let reregister = Command::SessionRegister {
        session_id: "big".into(),
        workspace_id: "w".into(),
        parent: None,
        headless: false,
    };
    let outcome = store
        .execute("reregister", &reregister, &reregister, 2)
        .unwrap()
        .outcome;
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    let mut pages = 0;
    let whole = client::read_all(|command| {
        pages += 1;
        if pages == 2 {
            let change = Command::SessionPrompt {
                session_id: "big".into(),
                summary: "changed while paging".into(),
                line_digests: Vec::new(),
            };
            let outcome = store
                .execute("change", &change, &change, 3)
                .unwrap()
                .outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        }
        let page = store
            .execute("read", &command, &command, 3)
            .unwrap()
            .outcome;
        if let Outcome::StatusRecords { records, .. } = &page {
            let size = serde_json::to_vec(records).unwrap().len();
            assert!(size < MAX_FRAME_BYTES, "a page of {size} bytes");
        }
        Ok(page)
    })
    .unwrap();
    assert!(pages > 3, "the record was read in parts and restarted");
    assert_eq!(whole.auto_checks()["w"].argv, largest_auto_check());
    assert_eq!(
        whole.activity()["big"].summary.as_deref(),
        Some("changed while paging")
    );
    assert_eq!(whole.activity()["big"].known.len(), 128);
}

/// A reader may ask for smaller pages (the MCP adapter does, since its reply
/// carries each page twice). Even a page size of nothing is raised to the
/// floor, so every page moves the cursor on and the pages still put back
/// exactly the state a full-size read gives.
#[test]
fn smaller_pages_asked_for_still_read_every_record() {
    let f = Fixture::new();
    f.fill_large();
    let mut store = Store::open(&f.state_dir().join("state.sqlite3")).unwrap();
    let full = client::read_all(|command| {
        Ok(store
            .execute("read", &command, &command, 3)
            .unwrap()
            .outcome)
    })
    .unwrap();
    let (mut pages, mut small_pages) = (0, 0);
    let small = client::read_all(|mut command| {
        if let Command::StatusRecords { page_bytes, .. } = &mut command {
            *page_bytes = Some(0);
        }
        let page = store
            .execute("read", &command, &command, 3)
            .unwrap()
            .outcome;
        if let Outcome::StatusRecords { records, .. } = &page {
            small_pages += 1;
            let size = serde_json::to_vec(records).unwrap().len();
            assert!(
                size <= 2 * langspan::store::MIN_PAGE_BYTES,
                "a page of {size} bytes"
            );
            assert!(!records.is_empty(), "a page without a record");
        }
        Ok(page)
    })
    .unwrap();
    client::read_all(|command| {
        pages += 1;
        Ok(store
            .execute("read", &command, &command, 3)
            .unwrap()
            .outcome)
    })
    .unwrap();
    assert!(
        small_pages > pages,
        "{small_pages} small pages, {pages} full"
    );
    assert_eq!(small, full);
}

#[test]
fn a_retried_landing_is_recognised_when_status_leaves_landings_out() {
    let mut f = Fixture::new();
    f.fill();
    let path = f.state_dir().join("state.sqlite3");
    let landed = Event::Landed {
        landing: Landing {
            landing_id: "land-done".into(),
            workspace_id: "w".into(),
            onto: "main".into(),
            commit_oid: "a".repeat(40),
            tree_oid: "b".repeat(40),
            inputs: vec!["c".repeat(40)],
            check_id: "check-done".into(),
            rebased: Vec::new(),
            adapted: Vec::new(),
        },
    };
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO events (event_json) VALUES (?1)",
            params![serde_json::to_string(&landed).unwrap()],
        )
        .unwrap();
    f.overflow();
    f.start();
    let Outcome::Status { summary, .. } = f.call("read", Command::Status).outcome else {
        panic!("status failed");
    };
    assert!(
        summary
            .unwrap()
            .omitted
            .iter()
            .any(|name| name == "landings"),
        "the fixture must make status leave landings out"
    );

    let (code, json) = f.cli(&[
        "land",
        "w",
        "--onto",
        "main",
        "--name",
        "unit",
        "feature",
        "--apply",
        "--request-id",
        "land-done",
        "--json",
    ]);
    assert_eq!(code, 0, "{json}");
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(report["replayed"], true, "{report}");
    assert_eq!(report["landing"]["landing_id"], "land-done", "{report}");
}

#[test]
fn doctor_reports_a_scanned_workspace_when_status_leaves_its_git_out() {
    let mut f = Fixture::new();
    let workspace = f.workspace();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "start",
        ],
    ] {
        let status = Process::new("git")
            .args(args)
            .current_dir(&workspace)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    f.fill();
    f.overflow();
    f.start();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let asks = Command::GraphReferences {
            workspace_id: "w".into(),
            name: "start".into(),
            limit: 1,
        };
        f.call("asks", asks);
        let (state, _) = client::status_from(&f.state_dir(), &["workspace_git"]).unwrap();
        if state.workspace_git().contains_key("w") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no scan completed: {:?}",
            state.workspace_git()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let Outcome::Status { summary, .. } = f.call("read", Command::Status).outcome else {
        panic!("status failed");
    };
    assert!(
        summary
            .unwrap()
            .omitted
            .iter()
            .any(|name| name == "workspace_git"),
        "the fixture must make status leave workspace_git out"
    );
    let home = f.root.join("home");
    fs::create_dir(&home).unwrap();
    let (_, text) = f.cli(&["doctor", "--all", "--home", home.to_str().unwrap()]);
    assert!(
        text.contains("Workspace w: scanned; repository and branch known"),
        "{text}"
    );
    assert!(!text.contains("no scan has completed yet"), "{text}");
}

#[test]
fn sixteen_sessions_in_one_checkout_beside_many_old_worktrees_get_a_status() {
    let mut f = Fixture::new();
    {
        let mut store = Store::open(&f.state_dir().join("state.sqlite3")).unwrap();
        let mut register = |id: String, root: String| {
            let command = Command::WorkspaceRegister {
                workspace_id: id.clone(),
                root,
            };
            let outcome = store.execute(&id, &command, &command, 1).unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        };
        register("w".into(), f.workspace());
        for index in 0..400 {
            let root = f.root.join(format!("worktrees/old-worktree-{index:03}"));
            fs::create_dir_all(&root).unwrap();
            register(
                format!("old-worktree-{index:03}"),
                root.to_str().unwrap().into(),
            );
        }
    }
    for entry in fs::read_dir(f.state_dir()).unwrap() {
        fs::set_permissions(entry.unwrap().path(), fs::Permissions::from_mode(0o600)).unwrap();
    }
    f.start();
    for index in 0..16 {
        let session = format!("agent-{index:02}");
        f.call(
            &format!("register-{session}"),
            Command::SessionRegister {
                session_id: session.clone(),
                workspace_id: "w".into(),
                parent: None,
                headless: false,
            },
        );
        let admitted = f.call(
            &format!("admit-{session}"),
            Command::Admit {
                session_id: session.clone(),
                paths: vec![format!("src/{session}.rs")],
                ttl_ms: 60_000,
            },
        );
        assert!(
            matches!(admitted.outcome, Outcome::Admitted { .. }),
            "{:?}",
            admitted.outcome
        );
    }

    let response = f.call("read", Command::Status);
    assert!(frame_bytes(&response) < MAX_FRAME_BYTES);
    let Outcome::Status { state, summary } = &response.outcome else {
        panic!("status failed: {:?}", response.outcome);
    };
    assert_eq!(state.sessions().len(), 16);
    assert_eq!(state.leases().len(), 16);
    assert!(state.workspaces().contains_key("w"));
    assert!(
        summary
            .as_ref()
            .unwrap()
            .omitted
            .iter()
            .any(|name| name == "workspaces"),
        "the fixture must make status leave workspaces out"
    );
    let (code, text) = f.cli(&["status"]);
    assert_eq!(code, 0, "{text}");
    for index in 0..16 {
        assert!(
            text.contains(&format!("Session agent-{index:02} in w")),
            "{text}"
        );
    }
    assert!(text.contains("langspan workspace list"), "{text}");
    let (whole, _) = client::status_from(&f.state_dir(), &["workspaces"]).unwrap();
    assert_eq!(whole.workspaces().len(), 401);
}

#[test]
fn a_malformed_status_cursor_is_refused_with_a_reason() {
    let mut f = Fixture::new();
    f.fill();
    f.start();
    let response = f.call(
        "read",
        Command::StatusRecords {
            after: Some("no-such-kind:0:x".into()),
            page_bytes: None,
        },
    );
    let Outcome::Error { code, message } = response.outcome else {
        panic!("a bad cursor was accepted: {:?}", response.outcome);
    };
    assert_eq!(code, "invalid_cursor");
    assert!(message.contains("--after"), "{message}");
}
