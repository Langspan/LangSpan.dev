//! Properties of the hooks' crate-private parts that fixed bugs violated:
//! #107, #958, #1402, #1408 and #1451. Compiled into the library's tests from
//! `src/hook.rs`.

use super::admit::whole_file_paths;
use super::deny::deny_stale;
use super::workspace::{resolve_shell, sessions_of_host};
use crate::hook::hosts_support::{self, Scratch};
use crate::hook_workspace::{HookDeadline, user_event_root};
use crate::install::Vendor;
use crate::regions::Edit;
use crate::shell::{change_note, note_changes};
use langspan_core::{Command, Event, FileKind, FileState, Outcome, StaleFile, State};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(unix)]
#[path = "hosts_ended.rs"]
mod ended;
#[path = "hosts_push.rs"]
mod push;

fn config(cases: u32) -> ProptestConfig {
    hosts_support::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts_hooks.txt"
        ),
        cases,
    )
}

/// Two repositories and a directory outside any, each with `a/b/c` below.
fn directories(base: &Path) -> [PathBuf; 3] {
    ["one", "two", "plain"].map(|dir| {
        let root = base.join(dir);
        std::fs::create_dir_all(root.join("a/b/c")).unwrap();
        if dir != "plain" {
            let deadline = Instant::now() + Duration::from_secs(10);
            crate::git::output(&root, &["init", "--quiet"], deadline, 8192).unwrap();
        }
        root
    })
}

fn below(depth: usize) -> &'static str {
    ["", "a", "a/b", "a/b/c"][depth]
}

fn version(tag: u8) -> FileState {
    FileState::Present {
        digest: format!("{tag:064x}"),
        kind: FileKind::Regular,
    }
}

#[derive(Debug, Clone)]
struct Changed {
    now: u8,
    /// The last shell command noted for the file: whose, and what it left.
    note: Option<(&'static str, u8)>,
    /// The session of the last edit the coordinator was told of.
    reported: Option<&'static str>,
}

fn changed() -> impl Strategy<Value = Changed> {
    let who = || prop::sample::select(&["claude-code.me", "claude-code.peer", "codex.other"][..]);
    (
        1_u8..4,
        prop::option::of((who(), 1_u8..4)),
        prop::option::of(who()),
    )
        .prop_map(|(now, note, reported)| Changed {
            now,
            note,
            reported,
        })
}

/// A host session, one whose ID only starts the same, a subagent of the
/// first (`subagent_session` joins its ID with a dot) and an unrelated one.
const HOSTS: [&str; 4] = ["agent", "agent1", "agent.w1", "other"];

/// Each host session of `entered` registered in its repositories: the state,
/// the session IDs of `HOSTS[asked]` and the names those are asked for by.
fn entered_sessions(
    entered: &BTreeSet<(usize, usize)>,
    asked: usize,
) -> (State, BTreeSet<String>, BTreeSet<String>) {
    let mut state = State::default();
    langspan_core::apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    let mut n = 0;
    let mut run = |command: Command| {
        n += 1;
        let decision = langspan_core::decide(&state, &command, &format!("r{n}"), n);
        let outcome = decision.outcome;
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        for event in &decision.events {
            langspan_core::apply(&mut state, event).unwrap();
        }
    };
    for workspace in 0..4 {
        run(Command::WorkspaceRegister {
            workspace_id: format!("repo-{workspace}"),
            root: format!("/repos/{workspace}"),
        });
    }
    let mut own = BTreeSet::new();
    let mut names = BTreeSet::from([HOSTS[asked].to_owned()]);
    for (host, workspace) in entered {
        let name = if *workspace == 0 {
            HOSTS[*host].to_owned()
        } else {
            crate::ids::workspace_session(HOSTS[*host], &format!("repo-{workspace}")).unwrap()
        };
        let id = format!("claude-code.{name}");
        run(Command::SessionRegister {
            session_id: id.clone(),
            workspace_id: format!("repo-{workspace}"),
            parent: None,
            headless: false,
        });
        if *host == asked {
            own.insert(id);
            names.insert(name);
        }
    }
    (state, own, names)
}

fn found_for(state: &State, name: &str) -> BTreeSet<String> {
    sessions_of_host(state, "claude-code", name)
        .into_iter()
        .collect()
}

proptest! {
    #![proptest_config(config(256))]

    /// Issue #958: a write that states a whole file is marked as one for
    /// each host whose edit is read here, whatever its content, and a
    /// replacement never is.
    #[test]
    fn every_whole_file_write_is_marked_as_one(
        host_tool in prop::sample::select(&[
            ("antigravity", "write_to_file", "CodeContent"),
            ("antigravity", "write_file", "Content"),
            ("claude-code", "Write", "content"),
        ][..]),
        content in "\\PC{0,40}",
        old in "[a-z]{1,8}",
        path in "[a-z]{1,8}\\.rs",
    ) {
        let (host, tool, field) = host_tool;
        let input = json!({ field: content });
        let read = |tool: &str, input: &Value| match host {
            "antigravity" => super::antigravity::replacement(tool, input),
            _ => super::claude_code::replacements(tool, input),
        };
        let marked = |edit: Option<Edit>| {
            let edits: Vec<(String, Edit)> =
                edit.map(|edit| (path.clone(), edit)).into_iter().collect();
            whole_file_paths(&edits, &[])
        };
        prop_assert_eq!(marked(read(tool, &input)), vec![path.clone()], "{} {}", host, tool);
        let (tool, input) = match host {
            "antigravity" => ("edit_file", json!({"Target": old, "Replacement": content})),
            _ => ("Edit", json!({"old_string": old, "new_string": content})),
        };
        prop_assert!(marked(read(tool, &input)).is_empty(), "{host} {tool}");
    }

    /// Issue #1451: a finished subagent's sessions are found in every
    /// repository it worked in, asked for by any one of them.
    #[test]
    fn a_host_sessions_ids_are_found_in_every_repository(
        entered in prop::collection::btree_set((0_usize..4, 0_usize..4), 1..10),
        asked in 0_usize..4,
    ) {
        let (state, own, names) = entered_sessions(&entered, asked);
        for name in names {
            let found = found_for(&state, &name);
            prop_assert!(own.is_subset(&found), "{name}: {found:?}, not all of {own:?}");
        }
    }

    /// The other half of the rule #1451's fix relies on: ending a host
    /// session's sessions ends no other host session's, its subagents'
    /// included, which are sessions of their own.
    #[test]
    fn no_other_host_sessions_id_is_found(
        entered in prop::collection::btree_set((0_usize..4, 0_usize..4), 1..10),
        asked in 0_usize..4,
    ) {
        let (state, own, names) = entered_sessions(&entered, asked);
        for name in names {
            let found = found_for(&state, &name);
            prop_assert!(found.is_subset(&own), "{name}: {found:?}, more than {own:?}");
        }
    }
}

proptest! {
    #![proptest_config(config(24))]

    /// Issue #107: a stale refusal says "outside any reported edit" only
    /// when nothing recorded explains the version on disk: no reported edit,
    /// and no noted shell command that left that version.
    #[test]
    fn a_change_a_shell_command_explains_is_never_called_outside_any_edit(
        files in prop::collection::vec(changed(), 1..4),
    ) {
        let base = Scratch::new("notes");
        let state = &base.0;
        let root = state.join("root");
        std::fs::create_dir(&root).unwrap();
        let mut stale = Vec::new();
        for (n, file) in files.iter().enumerate() {
            let path = format!("f{n}.rs");
            if let Some((session, left)) = file.note {
                let left = [(path.clone(), version(left))];
                note_changes(state, &root, session, Some("cargo fmt"), &left).unwrap();
            }
            stale.push(StaleFile {
                path,
                read: version(9),
                current: version(file.now),
                changed_by: file.reported.map(Into::into),
            });
        }
        let reply = deny_stale(&stale, "claude-code.me", |path| change_note(state, &root, path));
        let reply: Value = serde_json::from_str(&reply.stdout).unwrap();
        let reason = reply["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        for (n, file) in files.iter().enumerate() {
            let said = reason
                .split_once(&format!("\"f{n}.rs\" ("))
                .and_then(|(_, rest)| rest.split_once(')'))
                .map(|(said, _)| said)
                .unwrap_or_default();
            let explained = file.note.is_some_and(|(session, left)| {
                left == file.now && file.reported.is_none_or(|reported| reported == session)
            });
            let expected = match (explained, file.reported) {
                (true, _) => "changed by a shell command of",
                (false, Some(_)) => "last reported edit by session",
                (false, None) => "changed outside any reported edit",
            };
            prop_assert!(said.starts_with(expected), "{file:?}: {reason}");
        }
    }


}

/// Issue #1402: a directory is said to be outside any repository only
/// when Git said so. A budget that ran out is named as that.
#[test]
fn only_git_says_a_directory_is_in_no_repository() {
    let base = Scratch::new("placed");
    let dirs = directories(&base.0);
    proptest!(config(24), |(place in 0_usize..3,
        depth in 0_usize..4,
        overdue in prop::option::of(0_u64..5_000))| {
        const NO_REPOSITORY: &str = "host cwd is not inside a Git repository";
        let root = &dirs[place];
        let cwd = root.join(below(depth));
        let deadline = match overdue {
            Some(ms) => Instant::now().checked_sub(Duration::from_millis(ms)).unwrap(),
            None => Instant::now() + Duration::from_secs(10),
        };
        let placed = user_event_root(Vendor::Codex, cwd.to_str(), deadline, None, true).map_err(|r| r.detail);
        match (overdue, place) {
            (Some(_), _) => {
                let detail = placed.unwrap_err();
                let timed_out = detail.contains("did not answer");
                prop_assert!(detail != NO_REPOSITORY && timed_out, "{detail}");
            }
            (None, 2) => prop_assert_eq!(placed, Err(NO_REPOSITORY.to_owned())),
            (None, _) => prop_assert_eq!(placed.as_ref(), Ok(root)),
        }
    });
}

/// Issue #1408: a shell call that starts by entering a checkout is
/// observed in that one, wherever the session is; one that may leave it
/// again is observed where the session is.
#[test]
fn a_shell_call_is_observed_in_the_checkout_it_enters() {
    let base = Scratch::new("entered");
    let dirs = directories(&base.0);
    proptest!(config(24), |(session_in in (0_usize..2, 0_usize..4),
        enters in (0_usize..2, 0_usize..4),
        space in prop::sample::select(&[" ", "  ", "\t"][..]),
        runs in prop::sample::select(&["cargo fmt --all", "sh fmt.sh a.rs", "make x; ls"][..]),
        leaves in prop::option::of(
            prop::sample::select(&[" && cd /", " && (cd ..; ls)", "; pushd /"][..])
        ))| {
        let at = |(place, depth): (usize, usize)| dirs[place].join(below(depth));
        let file_not_state_dir = dirs[2].join("not-a-dir");
        std::fs::write(&file_not_state_dir, b"").unwrap();
        let config = super::Config {
            user_level: true,
            ..super::Config::new(file_not_state_dir, "", PathBuf::new(), Vendor::Codex)
        };
        let command =
            format!("cd{space}{} && {runs}{}", at(enters).display(), leaves.unwrap_or(""));
        let cwd = at(session_in);
        let deadline = HookDeadline::new(Instant::now() + Duration::from_secs(10), false);
        let session = ("s".to_owned(), None);
        let ((placed, _, _), _) =
            resolve_shell(&config, "codex", cwd.to_str(), &command, session, deadline)
                .map_err(|reply| TestCaseError::fail(reply.detail))?;
        let expected: &Path = &dirs[if leaves.is_none() { enters.0 } else { session_in.0 }];
        prop_assert_eq!(placed.root.as_path(), expected, "{}", command);
    });
}
