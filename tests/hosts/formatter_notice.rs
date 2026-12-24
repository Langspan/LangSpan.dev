#![cfg(unix)]
//! A workspace-wide formatter or golden update run by one session while
//! another live session in the same checkout has uncommitted changes in files
//! it may rewrite (issues #126 and #689), through the real hook executable, a
//! real daemon and a real Git repository: the hook's process, the daemon's
//! record of live sessions and Git's view of uncommitted files are what is
//! verified.
//!
//! The pre-tool hook holds the command once, naming the other sessions'
//! uncommitted files it may rewrite and how to scope it to the session's own
//! files. The same command again runs.

use crate::support;
use support::{HookRun, World, git};

use serde_json::json;

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const NOTICE: &str = "LangSpan held this command: scope it to the files you changed";
crate::fixture!(Fixture);

impl Fixture {
    fn with_sources(files: &[&str]) -> Self {
        let files: Vec<_> = files
            .iter()
            .map(|file| (*file, format!("// {file}\n")))
            .collect();
        Fixture(
            World::files("ls-formatter", &files)
                .committed()
                .started(&[]),
        )
    }

    /// `session` changes `file` to a text no other write gave it.
    fn write(&self, session: &str, file: &str) {
        let call = self.call_id();
        let content = format!("// {file}, changed by {session} in {call}\n");
        self.claude_writes(session, &call, file, &content);
    }

    /// A shell call as Claude Code sends it: the pre hook, then (the command
    /// itself is not run: only what LangSpan says before it matters here)
    /// the post hook. Returns the pre hook's reply.
    fn bash(&self, session: &str, command: &str) -> HookRun {
        let call = self.call_id();
        let hook = |phase: &str| {
            let input = json!({"command": command, "description": "format"});
            let mut event = self.tool_event(session, phase, &call, "Bash", input);
            event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
            self.hook("claude-code", event)
        };
        let pre = hook("PreToolUse");
        let post = hook("PostToolUse");
        assert!(!post.coverage.starts_with("denied"), "{post:?}");
        pre
    }
}

/// The reply lets the command run: no permission decision, no denial, and
/// nothing told.
fn not_refused(run: &HookRun) {
    assert!(!run.coverage.starts_with("denied"), "{run:?}");
    assert_eq!(run.decision(), None, "{run:?}");
    assert_eq!(run.context().unwrap_or_default(), "", "{run:?}");
}

/// The command is held: denied once, with a reason that names what it would
/// rewrite. Returns the reason.
fn held(run: &HookRun) -> String {
    assert_eq!(run.coverage, "denied_rewrite", "{run:?}");
    let reason = run.reason();
    assert!(reason.starts_with(NOTICE), "{run:?}");
    reason
}

fn alice() -> String {
    format!("claude-code session {ALICE}")
}

#[test]
fn a_workspace_formatter_is_held_once_naming_another_sessions_uncommitted_files() {
    let fixture = Fixture::with_sources(&["src/lib.rs", "src/bob.rs", "web/app.ts", "notes.txt"]);
    fixture.write(ALICE, "src/lib.rs");
    fixture.write(ALICE, "web/app.ts");
    fixture.write(ALICE, "notes.txt");
    fixture.write(BOB, "src/bob.rs");

    let run = fixture.bash(BOB, "cargo fmt --all");
    let reason = held(&run);
    assert!(reason.contains(&alice()), "{run:?}");
    assert!(reason.contains("\"src/lib.rs\""), "{run:?}");
    assert!(reason.contains("`rustfmt FILE...`"), "{run:?}");
    assert!(!reason.contains("web/app.ts"), "{run:?}");
    assert!(!reason.contains("notes.txt"), "{run:?}");
    assert!(!reason.contains("src/bob.rs"), "{run:?}");
    assert!(run.detail.contains("rewrite hold"), "{run:?}");

    for command in ["cargo fmt --all", "cargo fmt"] {
        not_refused(&fixture.bash(BOB, command));
    }

    let run = fixture.bash(BOB, "prettier --write .");
    let reason = held(&run);
    assert!(reason.contains(&alice()), "{run:?}");
    assert!(reason.contains("\"web/app.ts\""), "{run:?}");
    assert!(!reason.contains("src/lib.rs"), "{run:?}");
    not_refused(&fixture.bash(BOB, "npx prettier --write ."));
}

/// The hold asks about the sessions whose files the command may rewrite,
/// not about a list made for display, which names the 16 seen last: with 17
/// live sessions, Alice, seen longest ago, keeps her protection.
#[test]
fn the_longest_unseen_of_seventeen_live_sessions_still_has_its_files_protected() {
    let fixture = Fixture::with_sources(&["src/lib.rs", "src/bob.rs", "notes.txt"]);
    fixture.write(ALICE, "src/lib.rs");
    fixture.write(BOB, "src/bob.rs");
    for n in 1..=15 {
        let session = format!("00000000-0000-4000-8000-0000000001{n:02}");
        let input = json!({"file_path": fixture.work().join("notes.txt")});
        let call = fixture.call_id();
        let read = fixture.tool_event(&session, "PostToolUse", &call, "Read", input);
        let read = fixture.hook("claude-code", read);
        assert_eq!(read.coverage, "read_recorded", "{read:?}");
    }
    let run = fixture.bash(BOB, "cargo fmt --all");
    let reason = held(&run);
    assert!(reason.contains(&alice()), "{run:?}");
    assert!(reason.contains("\"src/lib.rs\""), "{run:?}");
}

#[test]
fn cargo_fmt_with_no_file_arguments_is_held() {
    let fixture = Fixture::with_sources(&["src/lib.rs", "src/bob.rs"]);
    fixture.write(ALICE, "src/lib.rs");
    fixture.write(BOB, "src/bob.rs");
    let run = fixture.bash(BOB, "cargo fmt");
    let reason = held(&run);
    assert!(reason.contains(&alice()), "{run:?}");
    assert!(reason.contains("\"src/lib.rs\""), "{run:?}");
}

/// Issue #689: a test run that rewrites every golden file whose test fails
/// is held while another live session has uncommitted files; one scoped to
/// the session's own tests is not.
#[test]
fn an_unscoped_golden_update_is_held_and_a_scoped_one_runs() {
    let fixture = Fixture::with_sources(&["tests/golden/alice.txt", "src/bob.rs"]);
    fixture.write(ALICE, "tests/golden/alice.txt");
    fixture.write(BOB, "src/bob.rs");
    for command in [
        "LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run -E 'test(bob)'",
        "LANGSPAN_UPDATE_GOLDEN=1 cargo test --test cli_transcript",
        "LANGSPAN_UPDATE_GOLDEN=1 cargo test bob_output",
        "cargo nextest run --workspace",
    ] {
        not_refused(&fixture.bash(BOB, command));
    }
    let run = fixture.bash(
        BOB,
        "LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run --workspace --locked",
    );
    let reason = held(&run);
    assert!(reason.contains(&alice()), "{run:?}");
    assert!(reason.contains("\"tests/golden/alice.txt\""), "{run:?}");
    assert!(reason.contains("-E 'test(NAME)'"), "{run:?}");
    not_refused(&fixture.bash(BOB, "LANGSPAN_UPDATE_GOLDEN=1 cargo test"));
}

#[test]
fn a_formatter_given_only_this_sessions_files_is_not_held() {
    let fixture = Fixture::with_sources(&["src/lib.rs", "src/bob.rs", "web/app.ts", "web/bob.ts"]);
    fixture.write(ALICE, "src/lib.rs");
    fixture.write(ALICE, "web/app.ts");
    fixture.write(BOB, "src/bob.rs");
    fixture.write(BOB, "web/bob.ts");
    for command in [
        "rustfmt --edition 2024 src/bob.rs",
        "prettier --write web/bob.ts",
        "npx prettier -w web/bob.ts",
        "cargo fmt --all -- --check",
        "cargo fmt --check",
        "prettier --check .",
    ] {
        not_refused(&fixture.bash(BOB, command));
    }
    let run = fixture.bash(BOB, "rustfmt --edition 2024 src/lib.rs");
    assert!(held(&run).contains("\"src/lib.rs\""), "{run:?}");
}

#[test]
fn a_hold_names_at_most_eight_files_and_counts_the_rest() {
    let files: Vec<String> = (0..10).map(|n| format!("src/f{n}.rs")).collect();
    let mut all: Vec<&str> = files.iter().map(String::as_str).collect();
    all.push("src/bob.rs");
    let fixture = Fixture::with_sources(&all);
    for file in &files {
        fixture.write(ALICE, file);
    }
    fixture.write(BOB, "src/bob.rs");
    let run = fixture.bash(BOB, "cargo fmt --all");
    let reason = held(&run);
    let named = files
        .iter()
        .filter(|file| reason.contains(&format!("\"{file}\"")))
        .count();
    assert_eq!(named, 8, "{run:?}");
    assert!(reason.contains("and 2 more file(s)"), "{run:?}");
}

#[test]
fn committed_changes_are_not_named() {
    let fixture = Fixture::with_sources(&["src/lib.rs", "src/bob.rs"]);
    fixture.write(ALICE, "src/lib.rs");
    fixture.write(BOB, "src/bob.rs");
    git(&fixture.work(), &["commit", "-q", "-am", "both"]);
    not_refused(&fixture.bash(BOB, "cargo fmt --all"));
    fixture.write(ALICE, "src/lib.rs");
    let run = fixture.bash(BOB, "cargo fmt --all");
    assert!(held(&run).contains("\"src/lib.rs\""), "{run:?}");
}

/// The review of #142: Alice's journaled write of a file is committed with
/// plain Git (the journal keeps it; only `commit --mine` forgets it), then Bob
/// changes the same file. The file differs from `HEAD` only by Bob's lines, so
/// Alice is not named, and the once-only hold is not spent on her: her
/// later uncommitted change of the file still holds it.
#[test]
fn a_session_whose_changes_of_a_dirty_file_were_committed_with_git_is_not_named() {
    let fixture = Fixture::with_sources(&["src/lib.rs"]);
    fixture.claude_writes(
        ALICE,
        "write-1",
        "src/lib.rs",
        "// src/lib.rs\nfn alice() {\n}\n",
    );
    git(&fixture.work(), &["commit", "-q", "-am", "alice"]);
    fixture.claude_writes(
        BOB,
        "write-2",
        "src/lib.rs",
        "// src/lib.rs\nfn alice() {\n}\nfn bob() {\n}\n",
    );
    not_refused(&fixture.bash(BOB, "cargo fmt --all"));

    let content = "// src/lib.rs\nfn alice() {\n    todo!()\n}\nfn bob() {\n}\n";
    let input = json!({"file_path": fixture.work().join("src/lib.rs"), "content": content});
    let stale = fixture.hook(
        "claude-code",
        fixture.tool_event(ALICE, "PreToolUse", "stale", "Write", input),
    );
    assert_eq!(stale.coverage, "denied_stale", "{stale:?}");
    fixture.claude_writes(ALICE, "write-3", "src/lib.rs", content);
    let run = fixture.bash(BOB, "cargo fmt --all");
    let reason = held(&run);
    assert!(reason.contains(&alice()), "{run:?}");
    assert!(reason.contains("\"src/lib.rs\""), "{run:?}");
}
