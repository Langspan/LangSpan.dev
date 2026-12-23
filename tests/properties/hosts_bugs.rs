//! Properties of host installs, whole-file writes and hook briefings that
//! fixed bugs violated: #130, #170, #898, #957, #1005, #1015 and #1333. The
//! `hosts_*.rs` files beside this one hold those of crate-private code.

#[path = "hosts_support.rs"]
mod hosts_support;

use crate::generators as g;
use hosts_support::Scratch;
use langspan::git::observer::same_root;
use langspan::install::same_directory;
use langspan::install::user_install::{McpServer, parse_codex, plan_codex};
use langspan::store::Store;
use langspan_core::{
    BRIEF_MESSAGES, Command, Event, FileKind, FileState, INFLIGHT_LINES, InflightSymbol,
    ObservedFile, Outcome, SourceOrigin, State, ToolIdentity, TypedMentions, apply, decide,
};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn config(cases: u32) -> ProptestConfig {
    hosts_support::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts_bugs.txt"
        ),
        cases,
    )
}

/// `target` reached through `links` symbolic links, each to the one before.
#[cfg(unix)]
fn linked(base: &Path, target: &Path, name: &str, links: usize) -> PathBuf {
    (0..links).fold(target.to_path_buf(), |target, n| {
        let link = base.join(format!("link-{name}-{n}"));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        link
    })
}

/// A foreign table Codex or its owner writes, with keys LangSpan's own entry
/// also has. The line before it may be blank or a comment.
fn foreign_table() -> impl Strategy<Value = String> {
    let lead = prop::sample::select(&["", "\n", "# note\n", "\n# note\n"][..]);
    let header = prop_oneof![
        "[a-z]{3,6}".prop_map(|name| format!("[mcp_servers.{name}]")),
        "[a-z]{3,6}".prop_map(|name| format!("[projects.\"/w/{name}\"]")),
    ];
    let keys = prop::sample::select(
        &[
            "command = \"npx\"\nargs = [\"-y\", \"docs\"]\n",
            "trust_level = \"trusted\"\n",
            "command = \"/opt/other\"\n",
            "",
        ][..],
    );
    (lead, header, keys).prop_map(|(lead, header, keys)| format!("{lead}{header}\n{keys}"))
}

fn server(state: &str) -> McpServer {
    McpServer {
        executable: "/opt/bin/langspan".into(),
        state_dir: state.into(),
        hooked_host: None,
        accept_push: false,
    }
}

/// `text` without the lines from LangSpan's begin marker to its end marker.
fn outside_block(text: &str) -> String {
    let mut inside = false;
    text.split_inclusive('\n')
        .filter(|line| {
            let begins = line.contains("langspan-managed:mcp:v1 begin");
            let ends = line.contains("langspan-managed:mcp:v1 end");
            inside |= begins;
            let keep = !inside;
            inside &= !ends;
            keep
        })
        .collect()
}

/// A step of the whole-file write model over three files.
#[derive(Debug, Clone)]
enum FileStep {
    Read(usize),
    PeerWrite(usize),
    WholeWrite(usize),
}

fn file_step() -> impl Strategy<Value = FileStep> {
    prop_oneof![
        (0_usize..3).prop_map(FileStep::Read),
        (0_usize..3).prop_map(FileStep::PeerWrite),
        (0_usize..3).prop_map(FileStep::WholeWrite),
        (0_usize..3).prop_map(FileStep::WholeWrite),
    ]
}

fn present(version: u64) -> FileState {
    FileState::Present {
        digest: format!("{version:064x}"),
        kind: FileKind::Regular,
    }
}

#[derive(Debug, Clone)]
enum MessageStep {
    /// The owner sends to one session, or to every session.
    Send(Option<usize>),
    /// A hook asks for a briefing; its reply reaches the host or is lost.
    Brief { reader: usize, written: bool },
}

fn message_step() -> impl Strategy<Value = MessageStep> {
    prop_oneof![
        2 => prop::option::of(0_usize..3).prop_map(MessageStep::Send),
        3 => (0_usize..3, any::<bool>())
            .prop_map(|(reader, written)| MessageStep::Brief { reader, written }),
    ]
}

struct Coordinator {
    store: Store,
    _scratch: Scratch,
    requests: u64,
}

impl Coordinator {
    fn new() -> Self {
        let scratch = Scratch::new("bugs");
        let store = Store::open(&scratch.0.join("langspan.sqlite3")).unwrap();
        let mut coordinator = Self {
            store,
            _scratch: scratch,
            requests: 0,
        };
        coordinator.ok(&Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        });
        for session in g::SESSIONS {
            coordinator.ok(&Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            });
        }
        coordinator
    }

    /// The request's ID and outcome, which is never an error.
    fn ok(&mut self, command: &Command) -> (String, Outcome) {
        self.prepared(command, command)
    }

    fn prepared(&mut self, original: &Command, prepared: &Command) -> (String, Outcome) {
        self.requests += 1;
        let id = format!("req-{}", self.requests);
        let now = 1_000 + self.requests;
        let outcome = self
            .store
            .execute(&id, original, prepared, now)
            .unwrap()
            .outcome;
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        (id, outcome)
    }
}

/// The briefing a prompt hook asks for: it confirms what its reply carried.
fn hook_brief(session: &str) -> Command {
    Command::Brief {
        session_id: session.into(),
        max_peers: 4,
        deliver: true,
        mid_turn: false,
        recent: false,
        recent_window_ms: None,
        mcp: false,
        left: Vec::new(),
        changes_only: false,
        confirm: true,
        confirm_messages: true,
        confirm_inflight: true,
        remote_messages: false,
    }
}

#[cfg(unix)]
proptest! {
    #![proptest_config(config(48))]

    /// Issue #130: two paths name one state directory exactly when they lead
    /// to one place, through any number of links, and also before the
    /// directory exists.
    #[test]
    fn a_state_directory_is_the_same_one_by_every_path_to_it(
        links in (0_usize..4, 0_usize..4),
        below in prop::collection::vec("[a-z]{1,4}", 0..3),
        created in any::<bool>(),
        elsewhere in any::<bool>(),
    ) {
        let scratch = Scratch::new("bugs");
        let (real, other) = (scratch.0.join("real"), scratch.0.join("other"));
        fs::create_dir(&real).unwrap();
        fs::create_dir(&other).unwrap();
        let suffix: PathBuf = below.iter().collect();
        let second = if elsewhere { &other } else { &real };
        if created {
            fs::create_dir_all(real.join(&suffix)).unwrap();
            fs::create_dir_all(other.join(&suffix)).unwrap();
        }
        let a = linked(&scratch.0, &real, "a", links.0).join(&suffix);
        let b = linked(&scratch.0, second, "b", links.1).join(&suffix);
        prop_assert_eq!(same_directory(&a, &b), !elsewhere, "{:?} and {:?}", a, b);
        prop_assert_eq!(same_directory(&b, &a), !elsewhere, "{:?} and {:?}", b, a);
    }

    /// Issue #170: a registered root and a resolved one are one checkout
    /// exactly when they lead to one directory; a root that leads nowhere
    /// is no checkout.
    #[test]
    fn a_checkout_is_the_same_one_through_every_link_to_it(
        links in (0_usize..4, 0_usize..4),
        elsewhere in any::<bool>(),
        removed in any::<bool>(),
    ) {
        let scratch = Scratch::new("bugs");
        let (real, other) = (scratch.0.join("real"), scratch.0.join("other"));
        fs::create_dir(&real).unwrap();
        fs::create_dir(&other).unwrap();
        let a = linked(&scratch.0, &real, "a", links.0);
        let b = linked(&scratch.0, if elsewhere { &other } else { &real }, "b", links.1);
        if removed {
            fs::remove_dir(&real).unwrap();
        }
        let same = !elsewhere && !removed;
        prop_assert_eq!(same_root(&a, &b), same, "{:?} and {:?}", a, b);
        prop_assert_eq!(same_root(&b, &a), same, "{:?} and {:?}", b, a);
    }
}

proptest! {
    #![proptest_config(config(256))]

    /// Issue #1333: whatever tables another tool wrote inside LangSpan's
    /// block, LangSpan reads its own entry there, and repairing or removing
    /// it keeps every other line of the file byte for byte.
    #[test]
    fn tables_another_tool_wrote_in_the_codex_block_survive_a_repair(
        before in prop::collection::vec(foreign_table(), 0..3),
        inside in prop::collection::vec(foreign_table(), 0..4),
        after in prop::collection::vec(foreign_table(), 0..3),
        moved in any::<bool>(),
    ) {
        let (before, inside, after) = (before.concat(), inside.concat(), after.concat());
        let installed = plan_codex(Some(&before), Some(&server("/s"))).unwrap();
        let end = installed.rfind("# langspan-managed:mcp:v1 end").unwrap();
        let (head, marker) = installed.split_at(end);
        let drifted = format!("{head}{inside}{marker}{after}");
        prop_assert_eq!(parse_codex(&drifted), Ok(Some(server("/s"))), "{}", drifted);

        let wanted = server(if moved { "/t" } else { "/s" });
        let repaired = plan_codex(Some(&drifted), Some(&wanted)).unwrap();
        prop_assert_eq!(parse_codex(&repaired), Ok(Some(wanted.clone())), "{}", &repaired);
        let installs_blank_line = if before.is_empty() { "" } else { "\n" };
        prop_assert_eq!(outside_block(&repaired), format!("{before}{installs_blank_line}{inside}{after}"));
        prop_assert_eq!(plan_codex(Some(&repaired), Some(&wanted)), Ok(repaired.clone()));

        let removed = plan_codex(Some(&drifted), None).unwrap();
        prop_assert_eq!(parse_codex(&removed), Ok(None));
        let kept = |text: &str| -> Vec<String> {
            text.lines().filter(|line| !line.is_empty()).map(str::to_owned).collect()
        };
        prop_assert_eq!(kept(&removed), kept(&format!("{before}{inside}{after}")));
    }

    /// Issues #898 and #957: a whole-file write is admitted exactly when the
    /// file is not on disk or its version there is the last one the session
    /// was given; a refusal gives it that version, so its repeat is admitted.
    #[test]
    fn a_whole_file_write_needs_the_version_on_disk(
        on_disk in prop::collection::vec(any::<bool>(), 3),
        steps in prop::collection::vec(file_step(), 1..24),
    ) {
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        let mut now = 0_u64;
        let mut run = |command: Command| {
            now += 1;
            let decision = decide(&state, &command, &format!("req-{now}"), now);
            for event in &decision.events {
                apply(&mut state, event).unwrap();
            }
            assert!(!matches!(decision.outcome, Outcome::Error { .. }), "{:?}", decision.outcome);
            decision.outcome
        };
        run(Command::WorkspaceRegister { workspace_id: "work".into(), root: "/repos/work".into() });
        for session in ["me", "peer"] {
            run(Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            });
        }
        let observe = |session: &str, path: &str, version: u64, origin| Command::ObserveSource {
            session_id: session.into(),
            files: vec![ObservedFile { path: path.into(), state: present(version) }],
            origin,
        };
        let mut disk: Vec<Option<u64>> =
            on_disk.iter().enumerate().map(|(n, there)| there.then_some(n as u64 + 1)).collect();
        let mut given: BTreeMap<usize, u64> = BTreeMap::new();
        let mut next = 100_u64;
        for step in steps {
            match step {
                FileStep::Read(file) => {
                    if let Some(version) = disk[file] {
                        run(observe("me", &format!("f{file}"), version, SourceOrigin::Read));
                        given.insert(file, version);
                    }
                }
                FileStep::PeerWrite(file) => {
                    next += 1;
                    disk[file] = Some(next);
                    run(observe("peer", &format!("f{file}"), next, SourceOrigin::Write));
                }
                FileStep::WholeWrite(file) => {
                    let path = format!("f{file}");
                    next += 1;
                    let outcome = run(Command::AdmitTool {
                        session_id: "me".into(),
                        paths: vec![path.clone()],
                        ttl_ms: 10_000,
                        operation: ToolIdentity {
                            operation_id: format!("op-{next}"),
                            source: "antigravity".into(),
                            tool: "write_to_file".into(),
                            input_digest: "a".repeat(64),
                        },
                        base: vec![ObservedFile {
                            path: path.clone(),
                            state: disk[file].map_or(FileState::Missing, present),
                        }],
                        regions: Vec::new(),
                        overwrites: Vec::new(),
                        whole_file: vec![path.clone()],
                        keys: Vec::new(),
                        called: Vec::new(),
                        exclusive_files: false,
                        revalidated_from: Vec::new(),
                        git_ignored: None,
                    });
                    let current = disk[file];
                    if current.is_none() || current == given.get(&file).copied() {
                        let Outcome::Admitted { lease } = outcome else {
                            return Err(TestCaseError::fail(format!("{path}: {outcome:?}")));
                        };
                        run(observe("me", &path, next, SourceOrigin::Write));
                        run(Command::Complete {
                            session_id: "me".into(),
                            lease_id: lease.lease_id.clone(),
                        });
                        disk[file] = Some(next);
                        given.insert(file, next);
                    } else {
                        let Outcome::StaleBase { stale, .. } = outcome else {
                            return Err(TestCaseError::fail(format!("{path} was not refused: {outcome:?}")));
                        };
                        prop_assert_eq!(stale.len(), 1);
                        prop_assert_eq!(&stale[0].current, &present(current.unwrap()));
                        given.insert(file, current.unwrap());
                    }
                }
            }
        }
    }
}

proptest! {
    #![proptest_config(config(24))]

    /// Issue #1005: a message is offered at each of its reader's briefings
    /// until one whose reply the hook wrote, and at none after it.
    #[test]
    fn a_message_is_owed_until_a_reply_that_carried_it_is_written(
        steps in prop::collection::vec(message_step(), 1..14),
    ) {
        let mut c = Coordinator::new();
        let mut owed: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let a_lost_then_a_written_reply = (0..3).flat_map(|reader| {
            [false, true].map(|written| MessageStep::Brief { reader, written })
        });
        for step in steps.into_iter().chain(a_lost_then_a_written_reply) {
            match step {
                MessageStep::Send(to) => {
                    let (id, _) = c.ok(&Command::SendMessage {
                        workspace_id: "work".into(),
                        from: None,
                        to: to.map(|n| g::SESSIONS[n].into()),
                        text: "hello".into(),
                        paths: Vec::new(),
                        to_paths: Vec::new(),
                        to_symbol: None,
                        remote: false,
                        sender_source: None,
                        now: false,
                    });
                    for reader in to.map_or(0..3, |n| n..n + 1) {
                        owed.entry(reader).or_default().insert(id.clone());
                    }
                }
                MessageStep::Brief { reader, written } => {
                    let session = g::SESSIONS[reader];
                    let (brief_id, outcome) = c.ok(&hook_brief(session));
                    let Outcome::Briefing { briefing } = outcome else {
                        return Err(TestCaseError::fail(format!("{outcome:?}")));
                    };
                    let shown: BTreeSet<String> =
                        briefing.messages.iter().map(|m| m.message_id.clone()).collect();
                    let left = owed.entry(reader).or_default();
                    prop_assert!(shown.is_subset(left), "{shown:?} of {left:?}");
                    prop_assert_eq!(shown.len(), left.len().min(BRIEF_MESSAGES), "{:?}", left);
                    if written && !shown.is_empty() {
                        c.ok(&Command::ConfirmMessageOutput {
                            session_id: session.into(),
                            brief_id,
                            message_ids: shown.iter().cloned().collect(),
                            inflight_keys: Vec::new(),
                        });
                        left.retain(|id| !shown.contains(id));
                    }
                }
            }
        }
    }

    /// Issue #1015: a peer's in-flight signature is offered at each briefing
    /// until one whose reply the hook wrote, and at none after it.
    #[test]
    fn an_inflight_signature_is_owed_until_a_reply_that_carried_it_is_written(
        count in 1_usize..8,
        replies in prop::collection::vec(any::<bool>(), 1..8),
    ) {
        let mut c = Coordinator::new();
        c.ok(&Command::WorkspaceRegister {
            workspace_id: "tree".into(),
            root: "/repos/tree".into(),
        });
        let me = g::SESSIONS[0];
        for workspace in ["work", "tree"] {
            c.ok(&Command::ObserveWorkspaceGit {
                workspace_id: workspace.into(),
                repository_id: "repo".into(),
                branch_ref: None,
            });
        }
        c.ok(&Command::ObserveSource {
            session_id: me.into(),
            files: vec![ObservedFile {
                path: "src/main.rs".into(),
                state: present(1),
            }],
            origin: SourceOrigin::Read,
        });
        let symbols: Vec<InflightSymbol> = (0..count)
            .map(|n| InflightSymbol {
                workspace_id: "tree".into(),
                path: "src/api.rs".into(),
                name: g::word(n),
                kind: "function".into(),
                signature: format!("pub fn {}()", g::word(n)),
                mentioned_in: vec!["src/main.rs".into()],
                renamed_from: None,
            })
            .collect();
        let prepared = Command::BriefPrepared {
            session_id: me.into(),
            max_peers: 4,
            deliver: true,
            mid_turn: false,
            recent: false,
            recent_window_ms: None,
            mcp: false,
            left: Vec::new(),
            changes_only: false,
            confirm: true,
            defer_messages: false,
            confirm_messages: true,
            confirm_inflight: true,
            remote_messages: false,
            inflight: symbols.clone(),
            inflight_partial: false,
            mentioned: BTreeSet::new(),
            typed: TypedMentions::default(),
        };
        let mut owed: BTreeSet<String> = symbols.iter().map(|s| s.name.clone()).collect();
        for written in replies {
            let (brief_id, outcome) = c.prepared(&hook_brief(me), &prepared);
            let Outcome::Briefing { briefing } = outcome else {
                return Err(TestCaseError::fail(format!("{outcome:?}")));
            };
            let shown: BTreeSet<String> = briefing.inflight.iter().map(|n| n.name.clone()).collect();
            prop_assert!(shown.is_subset(&owed), "{shown:?} of {owed:?}");
            prop_assert_eq!(shown.len(), owed.len().min(INFLIGHT_LINES), "{:?}", &owed);
            if written {
                let inflight_keys: Vec<String> =
                    briefing.inflight.iter().filter_map(|n| n.output_key.clone()).collect();
                if !inflight_keys.is_empty() {
                    c.ok(&Command::ConfirmMessageOutput {
                        session_id: me.into(),
                        brief_id,
                        message_ids: Vec::new(),
                        inflight_keys,
                    });
                }
                owed.retain(|name| !shown.contains(name));
            }
        }
    }
}
