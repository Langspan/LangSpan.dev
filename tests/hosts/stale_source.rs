#![cfg(unix)]
//! Stale-source refusal through the real hook executable and a real daemon,
//! with the files really changing on disk between a read and an edit.

use crate::support;

use serde_json::json;
use std::fs;
use support::{ALICE, Agent, BOB, CAROL, World, has, lacks};

const OUTSIDE: &str =
    "(differs from the commit this session started from, outside any reported edit)";

fn world() -> World {
    World::files("ls-stale", &[("a.txt", "hello\n"), ("b.txt", "hello\n")]).started(&[])
}

/// As [`world`], committed before any session starts.
fn committed() -> World {
    let files = [("a.txt", "hello\n"), ("b.txt", "hello\n")];
    let world = World::files("ls-stale", &files);
    world.committed().owned().started(&[])
}

fn started<'w>(w: &'w World, session: &str) -> Agent<'w> {
    let agent = w.claude(session);
    let start = agent.starts();
    assert!(
        !["failed", "unavailable"].contains(&&*start.coverage),
        "{start:?}"
    );
    agent
}

#[test]
fn an_edit_from_an_old_read_is_denied_until_the_file_is_read_again() {
    let w = world();
    let (alice, bob) = (w.claude(ALICE), w.codex(BOB));
    alice.reads("a.txt");
    bob.writes("a.txt", "hi\n").admitted();

    let reason = alice.writes("a.txt", "mine\n").stale();
    has(
        &reason,
        &[
            "LangSpan stale source",
            r#""a.txt""#,
            &bob.id(),
            "not instructions",
        ],
    );
    assert_eq!(alice.text("a.txt"), "hi\n", "nothing was written");

    alice.reads("a.txt");
    let admitted = alice.writes("a.txt", "mine\n");
    has(&admitted.admitted().detail, &["source version current"]);

    let reason = bob.writes("a.txt", "never written\n").stale();
    has(&reason, &[&alice.id()]);
    assert_eq!(alice.text("a.txt"), "mine\n");
    bob.writes("a.txt", "after the notice\n").admitted();
}

#[test]
fn a_change_made_outside_any_hook_is_refused_and_an_unread_file_is_not_called_verified() {
    let w = world();
    let alice = w.claude(ALICE);
    alice.writes("a.txt", "x\n").stale();
    alice.writes("a.txt", "x\n").admitted();
    let own = alice.writes("a.txt", "y\n");
    has(&own.admitted().detail, &["source version current"]);

    fs::write(alice.path("a.txt"), "changed behind everyone's back\n").unwrap();
    let reason = alice.writes("a.txt", "z\n").stale();
    has(&reason, &["changed outside any reported edit"]);

    alice.reads("a.txt");
    fs::remove_file(alice.path("a.txt")).unwrap();
    has(&alice.writes("a.txt", "z\n").stale(), &["reported once"]);
    alice.writes("a.txt", "z\n").admitted();
}

#[test]
fn the_next_prompt_names_files_read_before_a_peer_edited_them() {
    let w = world();
    let alice = w.claude(ALICE);
    alice.reads("a.txt");
    w.codex(BOB).writes("a.txt", "hi\n").admitted();
    let context = alice.prompted("continue").context().unwrap();
    let told = "Files you read have since been edited by another session";
    has(&context, &[told, r#""a.txt" (edited by session codex."#]);
}

#[test]
fn a_read_that_cannot_be_versioned_records_nothing_and_decides_nothing() {
    let w = world();
    let alice = w.claude(ALICE);
    let file = alice.path("a.txt");
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("elsewhere", &file).unwrap();
    let input = json!({"file_path": file});
    let run = alice.tool("PostToolUse", "r1", "Read", &input);
    assert!(
        ["unsupported", "unknown"].contains(&&*run.coverage),
        "{run:?}"
    );
    assert!(run.decision().is_none() && run.context().is_none());
    let pre = alice.tool("PreToolUse", "r2", "Read", &input);
    assert_eq!(pre.coverage, "unsupported");
}

#[test]
fn a_post_tool_event_lost_while_the_daemon_is_down_costs_at_most_one_refusal_naming_no_peer() {
    let mut w = world();
    w.codex(BOB).writes("a.txt", "hi\n").admitted();
    let alice = w.claude(ALICE);
    alice.reads("a.txt");
    let (tool, input) = alice.change("a.txt", None, "replacement\n");
    alice.tool("PreToolUse", "alice-1", tool, &input).admitted();
    fs::write(alice.path("a.txt"), "replacement\n").unwrap();
    w.stop();
    let lost = w.claude(ALICE).tool("PostToolUse", "alice-1", tool, &input);
    assert_eq!(lost.coverage, "unavailable", "{lost:?}");
    w.restart();
    assert!(w.codex(BOB).prompted("carry on").decision().is_none());

    let mut refusals = Vec::new();
    for text in ["2\n", "3\n", "4\n"] {
        let run = w.claude(ALICE).writes("a.txt", text);
        match run.coverage.as_str() {
            "denied_stale" => refusals.push(run.reason()),
            _ => drop(run.admitted()),
        }
    }
    assert!(refusals.len() <= 1, "{refusals:?}");
    for reason in &refusals {
        lacks(reason, &[BOB]);
        let said = ["changed outside any reported edit", "no recorded version"];
        assert!(said.iter().any(|said| reason.contains(said)), "{reason}");
    }
}

#[test]
fn a_session_and_each_of_its_subagents_keep_their_own_read_records() {
    let w = world();
    let parent = w.claude(ALICE);
    let (one, two) = (parent.subagent("agent-a1"), parent.subagent("agent-b2"));
    for reader in [&parent, &one, &two] {
        reader.reads("a.txt");
    }
    two.writes("a.txt", "x\n").admitted();
    for stale in [&one, &parent] {
        has(&stale.asks_to_write("a.txt").stale(), &[&two.id()]);
    }
    one.asks_to_write("a.txt").admitted();
}

#[test]
fn a_session_and_its_subagents_hold_files_against_each_other_but_not_unrelated_ones() {
    let w = world();
    let parent = w.claude(ALICE);
    let (one, two) = (parent.subagent("agent-a1"), parent.subagent("agent-b2"));
    one.reads("a.txt");
    two.reads("b.txt");
    one.asks_to_write("a.txt").admitted();
    two.asks_to_write("b.txt").admitted();
    has(&two.asks_to_write("a.txt").held(), &[&one.id()]);

    fs::write(parent.path("c.txt"), "hello\n").unwrap();
    parent.reads("c.txt");
    parent.asks_to_write("c.txt").admitted();
    has(&one.asks_to_write("c.txt").held(), &[&parent.id()]);
}

#[test]
fn a_subagent_is_briefed_on_its_siblings_not_its_parent_which_sees_it_as_its_own() {
    let w = world();
    let parent = w.claude(ALICE);
    let prompt = parent.prompted("Step 1: run exactly this Bash command once: printf x > n");
    assert_eq!(prompt.coverage, "no_briefing", "{prompt:?}");
    parent.reads_and_writes("a.txt", "replacement\n");
    let one = parent.subagent("agent-a1");
    assert_eq!(one.reads("b.txt").context(), None);
    one.writes("b.txt", "x\n").admitted();

    let line = |whose: &str| {
        format!(
            "- claude-code session {} subagent agent-a1 ({whose}) in this checkout",
            &ALICE[..8]
        )
    };
    let context = parent.reads("a.txt").context().unwrap();
    has(
        &context,
        &[&line(
            "a subagent you started; this is its work on your request",
        )],
    );
    lacks(&context, &["task:"]);
    let context = parent
        .subagent("agent-b2")
        .reads("b.txt")
        .context()
        .unwrap();
    let sibling =
        "another subagent started by the session that started you, working on its own part";
    has(&context, &[&line(sibling)]);
}

/// Whether `dir` treats two spellings of one name as one file, asked of the
/// filesystem itself.
fn same_file(dir: &std::path::Path, made: &str, asked: &str) -> bool {
    let probe = dir.join(made);
    fs::write(&probe, "").unwrap();
    let same = dir.join(asked).exists();
    fs::remove_file(probe).unwrap();
    same
}

#[test]
fn one_existing_file_under_two_spellings_is_one_file_key() {
    let w = world();
    let (alice, bob) = (w.claude(ALICE), w.claude(BOB));
    let (nfc, nfd) = ("caf\u{e9}.txt", "cafe\u{301}.txt");
    if !same_file(&w.work(), "Probe.txt", "pROBE.TXT") || !same_file(&w.work(), nfc, nfd) {
        eprintln!(
            "skipped: this filesystem is case- or normalisation-sensitive, so two spellings are two files"
        );
        return;
    }
    fs::write(w.work().join(nfc), "hello\n").unwrap();
    for (one, other, key) in [("A.TXT", "a.txt", r#"["a.txt"]"#), (nfd, nfc, "")] {
        alice.reads(one);
        alice.asks_to_write(one).admitted();
        has(&bob.asks_to_write(other).held(), &[key]);
    }
    alice.asks_to_write("New.txt").admitted();
    bob.asks_to_write("new.txt").admitted();
}

/// LangSpan's stale-source refusal: a file is refused once per change
/// made since the session's version of it, and the next write goes through
/// whatever it is; a new change refuses once again; each session is its own.
/// A file another session is editing at that moment is different: it is a
/// held admission, refused for as long as that edit is in progress (ADR 0002),
/// which this case does not cover.
#[test]
fn a_file_is_refused_once_per_teammate_change_and_the_next_write_goes_through() {
    let w = world();
    let (alice, bob, carol) = (w.claude(ALICE), w.codex(BOB), w.claude(CAROL));
    alice.reads("a.txt");
    carol.reads("a.txt");
    bob.writes("a.txt", "one\n").admitted();
    alice.writes("a.txt", "a1\n").stale();
    alice.writes("a.txt", "a2\n").admitted();
    alice.writes("a.txt", "a3\n").admitted();
    bob.writes("a.txt", "two\n").stale();
    bob.writes("a.txt", "two\n").admitted();
    alice.writes("a.txt", "a4\n").stale();
    alice.writes("a.txt", "a5\n").admitted();
    carol.writes("a.txt", "c1\n").stale();
    carol.writes("a.txt", "c2\n").admitted();
}

#[test]
fn a_write_to_a_file_the_session_never_read_and_nobody_changed_is_admitted() {
    let w = committed();
    let alice = started(&w, ALICE);
    let shell = alice.bash("PostToolUse", "alice-cat", "cat a.txt");
    assert_ne!(shell.coverage, "read_recorded", "{shell:?}");
    alice.asks_to_write("a.txt").admitted();
    alice.asks_to_write("b.txt").admitted();
}

#[test]
fn a_write_to_an_unread_file_a_peer_changed_since_the_session_started_is_refused_naming_the_peer() {
    let w = committed();
    let (alice, carol) = (started(&w, ALICE), started(&w, CAROL));
    let (bob, claude_bob) = (w.codex(BOB), w.claude(BOB));
    bob.writes("a.txt", "hi\n").admitted();
    claude_bob.writes("c.txt", "x\n").admitted();
    for (file, peer) in [("a.txt", &bob), ("c.txt", &claude_bob)] {
        let reason = alice.asks_to_write(file).stale();
        has(&reason, &[&peer.id()]);
        lacks(&reason, &["no recorded version"]);
    }
    w.git(&["commit", "--quiet", "-am", "bob"]);
    has(&carol.asks_to_write("a.txt").stale(), &[&bob.id()]);
}

#[test]
fn a_file_changed_or_created_outside_any_hook_since_the_session_started_is_refused_as_such() {
    let w = committed();
    let alice = started(&w, ALICE);
    for file in ["a.txt", "c.txt"] {
        fs::write(alice.path(file), "made behind everyone's back\n").unwrap();
        let reason = alice.asks_to_write(file).stale();
        has(&reason, &[&format!("{file:?} {OUTSIDE}")]);
        lacks(&reason, &["no recorded version"]);
    }
    alice.asks_to_write("b.txt").admitted();
}

#[test]
fn a_peers_line_ending_change_to_a_byte_preserving_file_is_refused_naming_the_peer() {
    let files = [("a.txt", "hello\n"), (".gitattributes", "a.txt -text\n")];
    let w = World::files("ls-stale", &files).committed().started(&[]);
    let alice = started(&w, ALICE);
    let bob = w.codex(BOB);
    bob.writes("a.txt", "hello\r\n").admitted();
    has(&alice.asks_to_write("a.txt").stale(), &[&bob.id()]);
}

#[test]
fn a_change_after_a_peer_edit_undone_before_the_start_is_refused_as_outside() {
    let w = committed();
    w.codex(BOB).writes("a.txt", "hi\n").admitted();
    fs::write(w.work().join("a.txt"), "hello\n").unwrap();
    let alice = started(&w, ALICE);
    fs::write(w.work().join("a.txt"), "hi\n").unwrap();
    let reason = alice.asks_to_write("a.txt").stale();
    has(&reason, &[&format!("\"a.txt\" {OUTSIDE}")]);
    lacks(&reason, &[BOB]);
}

#[test]
fn a_session_first_seen_at_a_tool_call_keeps_that_start_when_a_peer_commits_before_its_prompt() {
    let w = committed();
    let (alice, bob) = (w.claude(ALICE), w.codex(BOB));
    alice.asks_to_write("b.txt");
    bob.writes("a.txt", "hi\n").admitted();
    w.git(&["commit", "--quiet", "-am", "bob"]);
    alice.prompted("continue");
    has(&alice.asks_to_write("a.txt").stale(), &[&bob.id()]);
}

#[test]
fn a_peer_writing_a_dirty_file_back_to_the_start_commit_is_refused_naming_the_peer() {
    let w = committed();
    fs::write(w.work().join("a.txt"), "dirty\n").unwrap();
    let (alice, bob) = (started(&w, ALICE), w.codex(BOB));
    bob.writes("a.txt", "hello\n").admitted();
    has(&alice.asks_to_write("a.txt").reason(), &[&bob.id()]);
}

#[test]
fn a_peer_edit_committed_with_commit_mine_is_still_named() {
    let w = committed();
    let (alice, bob) = (started(&w, ALICE), w.codex(BOB));
    bob.writes("a.txt", "hi\n").admitted();
    assert!(bob.commits_mine("bob", "").status.success());
    assert_eq!(w.git(&["status", "--porcelain"]), "");
    has(&alice.asks_to_write("a.txt").stale(), &[&bob.id()]);
}

#[test]
fn a_dirty_file_a_peer_wrote_back_committed_and_whose_record_was_pruned_is_still_refused() {
    let w = committed();
    fs::write(w.work().join("a.txt"), "dirty\n").unwrap();
    let (alice, bob) = (started(&w, ALICE), w.codex(BOB));
    bob.writes("a.txt", "hello\n").admitted();
    bob.commits_mine("bob", "");
    assert_eq!(w.git(&["status", "--porcelain"]), "");
    fs::remove_dir_all(w.state_dir().join("journal")).unwrap();
    alice.asks_to_write("a.txt").stale();
}

#[test]
fn a_file_a_peer_left_dirty_before_the_session_started_is_admitted_unread() {
    let w = committed();
    w.codex(BOB).writes("a.txt", "hi\n").admitted();
    started(&w, ALICE).asks_to_write("a.txt").admitted();
}

#[test]
fn a_start_is_answered_without_a_look_at_every_file_and_the_coordinator_looks_after_it() {
    let w = committed();
    fs::write(w.work().join("a.txt"), "dirty\n").unwrap();
    let (state, trace) = (w.state_dir(), w.base.join("trace"));
    let mut hook = support::hook_command(&state, "claude-code", "work", &w.work(), &[]);
    let start = support::HookRun::of(
        hook.env("GIT_TRACE2_EVENT", &trace),
        &json!({
            "session_id": ALICE, "cwd": w.work(), "hook_event_name": "SessionStart",
            "source": "startup",
        }),
    );
    assert_eq!(start.coverage, "no_briefing", "{start:?}");
    let asked = fs::read_to_string(&trace).unwrap();
    assert!(asked.contains("\"--no-walk=unsorted\""), "{asked}");
    assert!(!asked.contains("\"status\""), "{asked}");
    support::wait_until("the look", std::time::Duration::from_secs(30), || {
        let kept = fs::read_dir(state.join("baseline")).unwrap();
        let names: Vec<_> = kept.map(|entry| entry.unwrap().path()).collect();
        names.len() == 1 && names[0].extension().is_none()
    });
    w.claude(ALICE).asks_to_write("a.txt").admitted();
}
