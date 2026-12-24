//! Properties of the coordination core and its store through their public API
//! (issues #244, #333, #1308 and #1352).

#[path = "core_scratch.rs"]
mod core_scratch;

use core_scratch::Scratch;
use langspan::store::Store;
use langspan_core::{
    Command, Event, FileState, ObservedFile, Outcome, RefusalKind, SettledOutcome, SourceOrigin,
    State, WaitResult, apply, decide,
};
use proptest::prelude::*;
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn config(cases: u32) -> ProptestConfig {
    core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_area.txt"
        ),
        cases,
    )
}

fn workspace(id: &str) -> Command {
    Command::WorkspaceRegister {
        workspace_id: id.into(),
        root: format!("/repos/{id}"),
    }
}

fn session(id: &str, workspace: &str) -> Command {
    Command::SessionRegister {
        session_id: id.into(),
        workspace_id: workspace.into(),
        parent: None,
        headless: false,
    }
}

struct Core {
    state: State,
    next: usize,
}

impl Core {
    fn new() -> Self {
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        Self { state, next: 0 }
    }

    fn ok(&mut self, command: Command, now_ms: u64) -> (Vec<Event>, Outcome) {
        self.next += 1;
        let decision = decide(&self.state, &command, &format!("r{}", self.next), now_ms);
        assert!(
            !matches!(decision.outcome, Outcome::Error { .. }),
            "{command:?}: {:?}",
            decision.outcome
        );
        for event in &decision.events {
            apply(&mut self.state, event).unwrap();
        }
        (decision.events, decision.outcome)
    }
}

fn missing(path: &str) -> ObservedFile {
    ObservedFile {
        path: path.into(),
        state: FileState::Missing,
    }
}

proptest! {
    #![proptest_config(config(128))]

    /// #244: whichever files can no longer be read after a wait, the write is
    /// refused once as a stale base over all its paths, only the readable
    /// files become known versions, and the refusal is settled once.
    #[test]
    fn a_wait_that_ends_unreadable_is_one_stale_refusal(
        readable in prop::collection::vec(any::<bool>(), 1..=6),
        waited_ms in 0..=60_000_u64,
    ) {
        let paths: Vec<String> = (0..readable.len()).map(|n| format!("src/{n}.rs")).collect();
        let changed: Vec<ObservedFile> = paths
            .iter()
            .zip(&readable)
            .filter(|(_, readable)| **readable)
            .map(|(path, _)| missing(path))
            .collect();
        let mut core = Core::new();
        core.ok(workspace("work"), 0);
        core.ok(session("bob", "work"), 0);
        core.ok(session("alice", "work"), 0);
        let (events, _) = core.ok(
            Command::RecordWait {
                session_id: "bob".into(),
                paths: paths.clone(),
                holder_session_id: Some("alice".into()),
                waited_ms,
                result: WaitResult::RefusedUnreadable,
                changed: changed.clone(),
                input_digest: None,
            },
            100,
        );
        let refusals: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::WriteRefused { kind, paths, .. } => Some((*kind, paths.clone())),
                _ => None,
            })
            .collect();
        prop_assert_eq!(refusals, vec![(RefusalKind::StaleBase, paths)]);
        let observed: Vec<ObservedFile> = events
            .iter()
            .filter_map(|event| match event {
                Event::SourceObserved { files, .. } => Some(files.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        prop_assert_eq!(observed, changed);
        let (events, _) = core.ok(
            Command::SessionStop {
                session_id: "bob".into(),
                failure: None,
                prompt_id: None,
            },
            200,
        );
        let settled: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::RefusalSettled { outcome, .. } => Some(*outcome),
                _ => None,
            })
            .collect();
        prop_assert_eq!(settled, vec![SettledOutcome::Stopped]);
    }

    /// #1308: a publication lists the completed writes of every session in
    /// the repository's worktrees, whichever of them publishes, and none
    /// from another repository.
    #[test]
    fn a_publication_covers_every_worktree_of_its_repository(
        publisher in 0..3_usize,
        homes in prop::collection::vec((0..4_usize, any::<bool>()), 1..=6),
    ) {
        let worktrees = ["w0", "w1", "w2", "foreign"];
        let mut core = Core::new();
        for id in worktrees {
            core.ok(workspace(id), 0);
            core.ok(
                Command::ObserveWorkspaceGit {
                    workspace_id: id.into(),
                    repository_id: if id == "foreign" { "repo-b" } else { "repo-a" }.into(),
                    branch_ref: None,
                },
                0,
            );
        }
        let mut expected = BTreeSet::new();
        for (index, (home, wrote)) in homes.iter().enumerate() {
            let prefix = format!("session{index}");
            let id = format!("codex.{prefix}");
            let path = format!("src/{index}.rs");
            core.ok(session(&id, worktrees[*home]), 0);
            let origin = if *wrote { SourceOrigin::Write } else { SourceOrigin::Read };
            core.ok(
                Command::ObserveSource {
                    session_id: id,
                    files: vec![missing(&path)],
                    origin,
                },
                10,
            );
            if *wrote && *home < 3 {
                expected.insert((prefix, vec![path]));
            }
        }
        core.ok(
            Command::RemoteEnable {
                workspace_id: worktrees[publisher].into(),
                remote: "origin".into(),
                participant: "a".repeat(32),
                name: "Alice".into(),
                share_task: false,
                publish_as_branch: false,
                share_messages: false,
            },
            10,
        );
        let (_, outcome) = core.ok(
            Command::RemoteOutbox { workspace_id: worktrees[publisher].into() },
            20,
        );
        let Outcome::RemoteOutbox { publication, .. } = outcome else {
            panic!("{outcome:?}");
        };
        let published: BTreeSet<_> = publication
            .work
            .into_iter()
            .map(|work| (work.session, work.recent))
            .collect();
        prop_assert_eq!(published, expected);
    }
}

fn request() -> impl Strategy<Value = Command> {
    let from = prop::sample::select(vec!["alice", "bob"]);
    let path = prop::sample::select(vec!["src/a.rs", "src/b.rs", "src/c.rs"]);
    prop_oneof![
        (from.clone(), any::<bool>(), "[a-z]{1,12}").prop_map(|(from, to_all, text)| {
            Command::SendMessage {
                workspace_id: "work".into(),
                from: None,
                to: (!to_all).then(|| from.into()),
                text,
                paths: Vec::new(),
                remote: false,
                to_symbol: None,
                to_paths: Vec::new(),
                sender_source: None,
                now: false,
            }
        }),
        (from.clone(), prop::sample::select(vec!["main", "trunk"])).prop_map(|(from, onto)| {
            Command::TakeTurn {
                workspace_id: "work".into(),
                onto: onto.into(),
                session_id: Some(from.into()),
                ttl_ms: 60_000,
                turn_id: None,
                queue: None,
            }
        }),
        (from.clone(), path).prop_map(|(from, path)| Command::Admit {
            session_id: from.into(),
            paths: vec![path.into()],
            ttl_ms: 60_000,
        }),
        (from, "[a-z]{1,12}").prop_map(|(from, summary)| Command::SessionPrompt {
            session_id: from.into(),
            summary,
            line_digests: Vec::new(),
        }),
    ]
}

fn open(path: &Path) -> Store {
    Store::open(path).unwrap()
}

/// The stored events other than those every open of the store appends.
fn effects(path: &Path) -> Vec<String> {
    let connection = Connection::open(path).unwrap();
    let mut rows = connection
        .prepare("SELECT event_json FROM events ORDER BY seq")
        .unwrap();
    rows.query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .filter(|json| {
            !["booted", "clock_anchored"]
                .iter()
                .any(|kind| json.starts_with(&format!("{{\"type\":\"{kind}\"")))
        })
        .collect()
}

proptest! {
    #![proptest_config(config(16))]

    /// #1352: whatever a request did, and whatever ran before and after it,
    /// a retry whose receipt can't be read never repeats an effect, and is
    /// answered as the request was when it had one.
    #[test]
    fn a_retry_with_an_unreadable_receipt_repeats_no_effect(
        before in prop::collection::vec(request(), 0..4),
        command in request(),
        after in prop::collection::vec(request(), 0..4),
    ) {
        let scratch = Scratch::new();
        let path = scratch.path().join("state.sqlite3");
        let mut store = open(&path);
        let run = |store: &mut Store, id: &str, command: &Command| {
            store.execute(id, command, command, 1).unwrap()
        };
        run(&mut store, "workspace", &workspace("work"));
        run(&mut store, "alice", &session("alice", "work"));
        run(&mut store, "bob", &session("bob", "work"));
        for (index, command) in before.iter().enumerate() {
            run(&mut store, &format!("before-{index}"), command);
        }
        let held = effects(&path).len();
        let original = run(&mut store, "first", &command);
        let had_effect = effects(&path).len() > held;
        for (index, command) in after.iter().enumerate() {
            run(&mut store, &format!("after-{index}"), command);
        }
        drop(store);
        Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE receipts SET outcome_json = '{broken' WHERE request_id = 'first'",
                [],
            )
            .unwrap();
        let mut store = open(&path);
        let stored = effects(&path);
        let retry = run(&mut store, "first", &command);
        prop_assert_eq!(effects(&path), stored);
        if had_effect {
            prop_assert!(retry.replayed, "{:?}", retry);
            prop_assert_eq!(retry.outcome, original.outcome);
        }
    }

    /// #333: a store holding a record this build can't read is refused with
    /// the name of the build that wrote it exactly when that build is newer,
    /// and nothing in it changes.
    #[test]
    fn a_newer_builds_unreadable_store_is_refused_by_name(
        part in 0..3_usize,
        newer in any::<bool>(),
        unreadable in any::<bool>(),
    ) {
        let scratch = Scratch::new();
        let path = scratch.path().join("state.sqlite3");
        let mut store = open(&path);
        store
            .execute("workspace", &workspace("work"), &workspace("work"), 1)
            .unwrap();
        drop(store);
        let mut version: Vec<u64> = env!("CARGO_PKG_VERSION")
            .split('.')
            .map(|part| part.parse().unwrap())
            .collect();
        if newer {
            version[part] += 1;
        } else {
            let mut older = version.clone();
            older[part] = older[part].saturating_sub(1);
            version = older.max(vec![0, 70, 0]);
        }
        let writer = version.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute("UPDATE newest_writer SET version = ?1", [&writer])
            .unwrap();
        if unreadable {
            connection
                .execute(
                    "INSERT INTO events (event_json) VALUES ('{\"type\":\"from_a_later_build\"}')",
                    [],
                )
                .unwrap();
        }
        let dump = || -> BTreeMap<String, Vec<String>> {
            [
                ("events", "SELECT event_json FROM events ORDER BY seq"),
                ("newest_writer", "SELECT version FROM newest_writer"),
            ]
            .into_iter()
            .map(|(table, sql)| {
                let mut rows = connection.prepare(sql).unwrap();
                let rows = rows.query_map([], |row| row.get(0)).unwrap();
                (table.to_owned(), rows.map(Result::unwrap).collect())
            })
            .collect()
        };
        let before = dump();
        match Store::open(&path) {
            Ok(_) => prop_assert!(!unreadable),
            Err(error) => {
                prop_assert!(unreadable, "{}", error);
                prop_assert_eq!(
                    error.to_string().contains(&format!("last written by LangSpan {writer}")),
                    newer,
                    "{}", error
                );
                prop_assert_eq!(dump(), before);
            }
        }
    }
}
