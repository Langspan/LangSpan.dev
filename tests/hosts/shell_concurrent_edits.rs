#![cfg(unix)]

use crate::support;
use support::{HookRun, World, git};

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";

struct Held {
    child: Child,
    signal: PathBuf,
}

impl Held {
    fn release(mut self) {
        fs::write(&self.signal, "").unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                return;
            }
            assert!(Instant::now() < deadline, "the held command did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        Fixture(
            World::files(
                "ls-shell-edit",
                &[("a.txt", "a line\n"), ("b.txt", "b line\n")],
            )
            .committed()
            .owned()
            .started(&[]),
        )
    }

    fn edit_marks(&self) -> Vec<PathBuf> {
        let folders = fs::read_dir(self.state_dir().join("shell/edits")).unwrap();
        folders
            .map(|folder| folder.unwrap().path())
            .filter(|folder| folder.is_dir())
            .flat_map(|folder| fs::read_dir(folder).into_iter().flatten())
            .map(|mark| mark.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .collect()
    }

    fn starts_with_a_clock_of_its_own(&mut self) {
        let ahead = self.base.join("clock-ahead");
        self.start(&[("LANGSPAN_TEST_CLOCK_AHEAD", ahead.to_str().unwrap())]);
    }

    fn lets_time_pass_until(&self, what: &str, done: impl Fn() -> bool) {
        let mut ahead = 0;
        support::wait_until(what, Duration::from_secs(20), || {
            ahead = (ahead + 10_000).min(3_600_000);
            fs::write(self.base.join("clock-ahead"), ahead.to_string()).unwrap();
            done()
        });
    }

    fn write_event(
        &self,
        session: &str,
        phase: &str,
        call: &str,
        file: &str,
        content: &str,
    ) -> HookRun {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "content": content});
        let mut event = self.tool_event(session, phase, call, "Write", input);
        event["tool_response"] = json!({"filePath": path});
        self.hook("claude-code", event)
    }

    fn held_command(&self, call: &str, then: &str) -> (String, PathBuf) {
        let signal = self.base.join(format!("go-{call}"));
        (
            format!("{}; {then}", support::until_there(signal.to_str().unwrap())),
            signal,
        )
    }

    fn start_held(&self, session: &str, call: &str, then: &str) -> (Held, String) {
        let (command, signal) = self.held_command(call, then);
        let pre = self.claude_bash(session, "PreToolUse", call, &command);
        assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
        let child = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", &command])
            .current_dir(self.work())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        (Held { child, signal }, command)
    }

    fn credited(&self, session: &str, tool: &str) -> Vec<String> {
        let outcome = self.json(&["events", "--limit", "1000"]);
        let events = outcome["events"].as_array().unwrap().iter();
        let mut paths: Vec<String> = events
            .map(|event| &event["event"])
            .filter(|event| {
                event["type"] == "operation_observed"
                    && event["observation"]["tool"] == tool
                    && event["observation"]["session_id"] == format!("claude-code.{session}")
            })
            .flat_map(|event| event["observation"]["paths"].as_array().unwrap().clone())
            .map(|path| path.as_str().unwrap().to_owned())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    fn commit_mine(&self, session: &str, call: &str, message: &str) -> std::process::Output {
        self.commit_named(session, call, message, "")
    }

    fn commit_named(
        &self,
        session: &str,
        call: &str,
        message: &str,
        paths: &str,
    ) -> std::process::Output {
        let commit = format!(
            "'{}' --state-dir '{}' commit --mine -m '{message}' {paths}",
            env!("CARGO_BIN_EXE_langspan"),
            self.state_dir().display()
        );
        let pre = self.claude_bash(session, "PreToolUse", call, &commit);
        assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
        let ran = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", &commit])
            .current_dir(self.work())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
            .output()
            .unwrap();
        self.claude_bash(session, "PostToolUse", call, &commit);
        ran
    }

    fn formatter(&self, files: &[&str]) -> String {
        let scratch = self.base.join("formatted");
        files
            .iter()
            .map(|file| {
                format!(
                    "sed 's/,\\([^ ]\\)/, \\1/g' {file} > '{scratch}' && cat '{scratch}' > {file}",
                    scratch = scratch.display()
                )
            })
            .collect::<Vec<_>>()
            .join(" && ")
    }

    fn run_shell(&self, session: &str, call: &str, command: &str) -> HookRun {
        let pre = self.claude_bash(session, "PreToolUse", call, command);
        assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
        let status = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(self.work())
            .status()
            .unwrap();
        assert!(status.success(), "{command}");
        self.claude_bash(session, "PostToolUse", call, command)
    }

    fn run_held_shell(&self, session: &str, call: &str, command: &str) -> HookRun {
        let held = self.claude_bash(session, "PreToolUse", &format!("{call}-held"), command);
        assert_eq!(held.coverage, "denied_rewrite", "{held:?}");
        self.run_shell(session, call, command)
    }

    fn try_edit(&self, session: &str, call: &str, file: &str, old: &str, new: &str) -> HookRun {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        let mut event = self.tool_event(session, "PreToolUse", call, "Edit", input);
        let pre = self.hook("claude-code", &event);
        if pre.coverage != "admitted" {
            return pre;
        }
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains(old), "{file} lacks {old:?}");
        fs::write(&path, content.replacen(old, new, 1)).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        event["tool_response"] = json!({"filePath": path});
        let post = self.hook("claude-code", event);
        assert_eq!(post.coverage, "observed", "{post:?}");
        pre
    }

    fn head_files(&self) -> String {
        git(
            &self.work(),
            &["show", "--name-only", "--format=%s", "HEAD"],
        )
    }

    fn status(&self) -> String {
        git(&self.work(), &["status", "--porcelain=v1"])
    }
}

#[test]
fn an_edit_another_session_makes_during_a_long_command_is_the_editors() {
    let f = Fixture::new();
    f.claude_reads(ALICE, "alice-read", "a.txt");
    let (held, command) = f.start_held(ALICE, "alice-1", "printf mine > mine.txt");
    f.claude_writes(BOB, "bob-1", "a.txt", "Bob's line\n");
    held.release();

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(
        post.detail
            .contains("1 changed file(s) attributed to this session"),
        "{post:?}"
    );
    assert!(
        post.detail.contains("1 to another session's edit"),
        "{post:?}"
    );
    assert_eq!(f.credited(ALICE, "Bash"), ["mine.txt"]);
    assert_eq!(f.credited(BOB, "Write"), ["a.txt"]);

    let stale = f.write_event(ALICE, "PreToolUse", "alice-2", "a.txt", "Alice's\n");
    assert_eq!(stale.coverage, "denied_stale", "{stale:?}");
    let own = f.write_event(ALICE, "PreToolUse", "alice-3", "mine.txt", "more\n");
    assert_eq!(own.coverage, "admitted", "{own:?}");
    assert!(own.detail.contains("source version current"), "{own:?}");
}

#[test]
fn a_file_changed_by_both_the_command_and_another_sessions_edit_is_unknown() {
    let f = Fixture::new();
    f.claude_reads(ALICE, "alice-read", "a.txt");
    let (held, command) = f.start_held(ALICE, "alice-1", "printf 'more\\n' >> a.txt");
    f.claude_writes(BOB, "bob-1", "a.txt", "Bob's line\n");
    held.release();
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "Bob's line\nmore\n"
    );

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail
            .contains("0 changed file(s) attributed to this session"),
        "{post:?}"
    );
    assert!(f.credited(ALICE, "Bash").is_empty());

    let alice = f.write_event(ALICE, "PreToolUse", "alice-2", "a.txt", "x\n");
    assert_eq!(alice.coverage, "denied_stale", "{alice:?}");
    let bob = f.write_event(BOB, "PreToolUse", "bob-2", "a.txt", "y\n");
    assert_eq!(bob.coverage, "denied_stale", "{bob:?}");
    assert!(!alice.reason().contains("shell command"), "{alice:?}");
    assert!(!bob.reason().contains("shell command"), "{bob:?}");
}

#[test]
fn a_file_another_session_is_still_editing_when_the_command_ends_is_unknown() {
    let f = Fixture::new();
    let (held, command) = f.start_held(ALICE, "alice-1", "true");
    f.claude_reads(BOB, "bob-1-read", "b.txt");
    let pre = f.write_event(BOB, "PreToolUse", "bob-1", "b.txt", "Bob's\n");
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    fs::write(f.work().join("b.txt"), "Bob's\n").unwrap();
    held.release();

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(f.credited(ALICE, "Bash").is_empty());
    let done = f.write_event(BOB, "PostToolUse", "bob-1", "b.txt", "Bob's\n");
    assert_eq!(done.coverage, "observed", "{done:?}");
    assert_eq!(f.credited(BOB, "Write"), ["b.txt"]);
}

#[test]
fn commit_mine_after_a_long_command_commits_its_own_lines_and_leaves_the_editors() {
    let f = Fixture::new();
    let (held, command) = f.start_held(ALICE, "alice-1", "printf 'mine\\n' >> a.txt");
    f.claude_writes(BOB, "bob-1", "b.txt", "Bob's line\n");
    held.release();
    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");

    let commit = format!(
        "'{}' --state-dir '{}' commit --mine -m 'Alice: mine'",
        env!("CARGO_BIN_EXE_langspan"),
        f.state_dir().display()
    );
    let pre = f.claude_bash(ALICE, "PreToolUse", "alice-2", &commit);
    assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
    let ran = Process::new("/bin/sh")
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["-c", &commit])
        .current_dir(f.work())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
        .output()
        .unwrap();
    f.claude_bash(ALICE, "PostToolUse", "alice-2", &commit);
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let head = f.head_files();
    assert!(head.starts_with("Alice: mine\n"), "{head}");
    assert!(head.contains("a.txt") && !head.contains("b.txt"), "{head}");
    assert_eq!(f.status(), " M b.txt\n");
    assert_eq!(
        fs::read_to_string(f.work().join("b.txt")).unwrap(),
        "Bob's line\n"
    );
}

fn generate_during_bobs_command(f: &Fixture) {
    let (held, bobs) = f.start_held(BOB, "bob-run", "true");
    let post = f.run_shell(
        ALICE,
        "alice-gen",
        "mkdir -p gen; for out in gen/out.txt; do printf 'generated\\n' > \"$out\"; done; for t in a.txt; do printf 'more\\n' >> \"$t\"; done",
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
    held.release();
    f.claude_bash(BOB, "PostToolUse", "bob-run", &bobs);
}

#[test]
fn commit_mine_takes_named_files_its_command_generated_during_another_sessions_command() {
    let f = Fixture::new();
    generate_during_bobs_command(&f);

    let plain = f.commit_mine(ALICE, "alice-1", "Alice: all");
    let text = said(&plain);
    assert!(plain.status.success(), "{text}");
    assert!(text.contains("gen/out.txt (no session's)"), "{text}");
    assert!(text.contains("is committed when you name it"), "{text}");

    let unchanged = f.commit_named(ALICE, "alice-2", "Alice: b", "b.txt");
    assert!(!unchanged.status.success());
    assert!(
        said(&unchanged).contains("b.txt has no uncommitted change"),
        "{}",
        said(&unchanged)
    );
    let outside = f.commit_named(ALICE, "alice-3", "Alice: out", "../state");
    assert!(!outside.status.success());
    assert!(
        said(&outside).contains("is not a file in this checkout"),
        "{}",
        said(&outside)
    );

    let named = f.commit_named(ALICE, "alice-4", "Alice: generated", "gen/out.txt ./a.txt");
    let text = said(&named);
    assert!(named.status.success(), "{text}");
    assert!(
        text.contains("Taken whole because you named them") && text.contains("a.txt, gen/out.txt"),
        "{text}"
    );
    let head = f.head_files();
    assert_eq!(head, "Alice: generated\n\na.txt\ngen/out.txt\n", "{head}");
    assert_eq!(f.status(), "");
}

#[test]
fn commit_mine_refuses_a_named_file_another_session_has_uncommitted_lines_in() {
    let f = Fixture::new();
    f.claude_writes(BOB, "bob-1", "a.txt", "a line\nBob's line\n");
    generate_during_bobs_command(&f);

    let named = f.commit_named(ALICE, "alice-1", "Alice: generated", "a.txt");
    let text = said(&named);
    assert_eq!(named.status.code(), Some(1), "{text}");
    assert!(
        text.contains(&format!(
            "a.txt (lines 2-3): you named it, but another session (claude-code.{BOB}) has uncommitted changes in it"
        )),
        "{text}"
    );
    assert!(
        f.head_files().starts_with("start\n"),
        "nothing is committed"
    );
    assert_eq!(f.status(), " M a.txt\n?? gen/\n");
}

#[test]
fn a_formatter_keeps_its_sessions_own_file_when_another_file_it_rewrote_is_contested() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "a.txt", "a line\nfn alice(x,y) {}\n");
    let (held, command) = f.start_held(ALICE, "alice-2", &f.formatter(&["a.txt", "b.txt"]));
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");
    held.release();
    assert_eq!(
        fs::read_to_string(f.work().join("b.txt")).unwrap(),
        "b line\nfn bob(x, y) {}\n"
    );

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-2", &command);
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail
            .contains("1 changed file(s) attributed to this session")
            && post.detail.contains("1 attributed to no session"),
        "{post:?}"
    );
    assert_eq!(f.credited(ALICE, "Bash"), ["a.txt"]);

    let ran = f.commit_mine(ALICE, "alice-3", "Alice: formatted");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let head = f.head_files();
    assert!(head.starts_with("Alice: formatted\n"), "{head}");
    assert!(head.contains("a.txt") && !head.contains("b.txt"), "{head}");
    assert_eq!(
        git(&f.work(), &["show", "HEAD:a.txt"]),
        "a line\nfn alice(x, y) {}\n"
    );
    assert_eq!(f.status(), " M b.txt\n");
}

#[test]
fn a_formatter_rewriting_another_sessions_uncommitted_lines_does_not_take_them() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "a.txt", "a line\nfn alice(x,y) {}\n");
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");

    let post = f.run_shell(ALICE, "alice-2", &f.formatter(&["a.txt", "b.txt"]));
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["a.txt"]);

    let ran = f.commit_mine(ALICE, "alice-3", "Alice: formatted");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let head = f.head_files();
    assert!(head.contains("a.txt") && !head.contains("b.txt"), "{head}");
    assert_eq!(f.status(), " M b.txt\n");
    assert_eq!(
        fs::read_to_string(f.work().join("b.txt")).unwrap(),
        "b line\nfn bob(x, y) {}\n"
    );
}

fn said(ran: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    )
}

#[test]
fn a_formatter_reformatting_only_its_sessions_lines_during_another_sessions_command_is_credited() {
    let f = Fixture::new();
    f.claude_writes(
        ALICE,
        "alice-1",
        "a.txt",
        "a line\nfn alice(x,y) {}\nfn more(p,q,r) {}\n",
    );
    let (bob, bob_command) = f.start_held(BOB, "bob-1", "true");

    let post = f.run_shell(ALICE, "alice-2", &f.formatter(&["a.txt"]));
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["a.txt"]);

    let ran = f.commit_mine(ALICE, "alice-3", "Alice: formatted");
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:a.txt"]),
        "a line\nfn alice(x, y) {}\nfn more(p, q, r) {}\n"
    );
    assert_eq!(f.status(), "");
    bob.release();
    f.claude_bash(BOB, "PostToolUse", "bob-1", &bob_command);
}

#[test]
fn a_line_the_other_sessions_command_also_changed_is_credited_to_no_session() {
    let f = Fixture::new();
    fs::write(f.work().join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    git(&f.work(), &["commit", "-q", "-am", "five lines"]);
    f.claude_writes(
        ALICE,
        "alice-1",
        "a.txt",
        "fn alice(x,y) {}\ntwo\nthree\nfour\nfn other(x,y) {}\n",
    );
    let scratch = f.base.join("bob-scratch");
    let (bob, bob_command) = f.start_held(
        BOB,
        "bob-1",
        &format!(
            "sed '5s/(x,y)/(x,z)/' a.txt > '{0}' && cat '{0}' > a.txt",
            scratch.display()
        ),
    );
    let (alice, alice_command) = f.start_held(ALICE, "alice-2", &f.formatter(&["a.txt"]));
    bob.release();
    alice.release();
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "fn alice(x, y) {}\ntwo\nthree\nfour\nfn other(x, z) {}\n"
    );

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-2", &alice_command);
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail
            .contains("1 of them keep the authors of the lines the command only reformatted"),
        "{post:?}"
    );
    assert!(f.credited(ALICE, "Bash").is_empty());
    f.claude_bash(BOB, "PostToolUse", "bob-1", &bob_command);

    let ran = f.commit_mine(ALICE, "alice-3", "Alice: formatted");
    assert_eq!(ran.status.code(), Some(3), "{}", said(&ran));
    let refused = said(&ran);
    assert!(
        refused.contains("a.txt (line 5): part of it was written by this session and part by another session or by none")
            && !refused.contains("line 1"),
        "{refused}"
    );
    assert_eq!(f.head_files(), "Alice: formatted\n\na.txt\n");
    assert_eq!(
        git(&f.work(), &["show", "HEAD:a.txt"]),
        "fn alice(x, y) {}\ntwo\nthree\nfour\nfive\n"
    );
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "fn alice(x, y) {}\ntwo\nthree\nfour\nfn other(x, z) {}\n"
    );
}

#[test]
fn a_formatter_during_another_sessions_command_still_takes_none_of_its_lines() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "a.txt", "a line\nfn alice(x,y) {}\n");
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");
    let (bob, bob_command) = f.start_held(BOB, "bob-2", "true");

    let post = f.run_shell(ALICE, "alice-2", &f.formatter(&["a.txt", "b.txt"]));
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail
            .contains("1 changed file(s) attributed to this session")
            && post.detail.contains("1 attributed to no session"),
        "{post:?}"
    );
    assert_eq!(f.credited(ALICE, "Bash"), ["a.txt"]);
    bob.release();
    f.claude_bash(BOB, "PostToolUse", "bob-2", &bob_command);

    let ran = f.commit_mine(ALICE, "alice-3", "Alice: formatted");
    assert!(ran.status.success(), "{}", said(&ran));
    let head = f.head_files();
    assert!(head.contains("a.txt") && !head.contains("b.txt"), "{head}");
    assert_eq!(f.status(), " M b.txt\n");
}

#[test]
fn a_formatter_rewriting_another_sessions_committed_lines_is_credited() {
    let f = Fixture::new();
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");
    git(&f.work(), &["commit", "-q", "-am", "Bob: committed"]);
    let post = f.run_shell(ALICE, "alice-1", &f.formatter(&["b.txt"]));
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["b.txt"]);
}

#[test]
fn a_command_adding_to_another_sessions_file_without_rewriting_its_lines_is_credited() {
    let f = Fixture::new();
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nBob's line\n");
    let post = f.run_shell(
        ALICE,
        "alice-1",
        "for f in b.tx*; do printf 'mine\\n' >> $f; done",
    );
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["b.txt"]);
}

#[test]
fn a_refusal_after_another_sessions_formatter_names_its_session_and_command() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "a.txt", "a line\nfn alice(x,y) {}\n");
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");
    let post = f.run_shell(ALICE, "alice-2", &f.formatter(&["a.txt", "b.txt"]));
    assert_eq!(post.coverage, "contested", "{post:?}");

    let bob = f.write_event(BOB, "PreToolUse", "bob-2", "b.txt", "y\n");
    assert_eq!(bob.coverage, "denied_stale", "{bob:?}");
    assert!(
        bob.reason().contains(&format!(
            "\"b.txt\" (changed by a shell command of claude-code session {ALICE}: sed "
        )),
        "{bob:?}"
    );
    assert!(
        !bob.reason().contains("outside any reported edit"),
        "{bob:?}"
    );
}

#[test]
fn a_refusal_after_another_sessions_credited_shell_command_says_it_was_a_command() {
    let f = Fixture::new();
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");
    git(&f.work(), &["commit", "-q", "-am", "Bob: committed"]);
    let post = f.run_shell(ALICE, "alice-1", &f.formatter(&["b.txt"]));
    assert_eq!(post.coverage, "shell_observed", "{post:?}");

    let bob = f.write_event(BOB, "PreToolUse", "bob-2", "b.txt", "y\n");
    assert_eq!(bob.coverage, "denied_stale", "{bob:?}");
    assert!(
        bob.reason().contains(&format!(
            "(changed by a shell command of claude-code session {ALICE}: sed "
        )),
        "{bob:?}"
    );
}

#[test]
fn the_command_named_in_a_refusal_is_redacted_and_capped_and_must_match_the_file() {
    let f = Fixture::new();
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\n");
    f.claude_writes(BOB, "bob-2", "a.txt", "a line\nBob's\n");
    let secret = concat!("ghp", "_0123456789abcdefghijABCDEFGHIJ012345");
    let padding = "x".repeat(400);
    let command = format!(
        "GITHUB_TOKEN={secret} true; for f in b.txt a.txt; do printf 'more\\n' >> $f; done; : {padding}"
    );
    f.run_shell(ALICE, "alice-1", &command);

    let bob = f.write_event(BOB, "PreToolUse", "bob-3", "b.txt", "y\n");
    assert_eq!(bob.coverage, "denied_stale", "{bob:?}");
    assert!(
        bob.reason().contains(&format!(
            "(changed by a shell command of claude-code session {ALICE}: GITHUB_TOKEN=[redacted] true;"
        )),
        "{bob:?}"
    );
    assert!(!bob.reason().contains(secret), "{bob:?}");
    assert!(!bob.reason().contains(&padding), "{bob:?}");
    assert!(bob.reason().contains('…'), "{bob:?}");

    fs::write(f.work().join("a.txt"), "rewritten by hand\n").unwrap();
    let again = f.write_event(BOB, "PreToolUse", "bob-4", "a.txt", "z\n");
    assert_eq!(again.coverage, "denied_stale", "{again:?}");
    assert!(
        again.reason().contains("changed outside any reported edit"),
        "{again:?}"
    );
    assert!(!again.reason().contains("shell command"), "{again:?}");
}

fn age(path: &Path, age: Duration) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - age)
        .unwrap();
}

fn files_with(directory: &Path, extension: &str) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == extension))
        .collect()
}

fn backdate_running_command(state: &Path, by: Duration) {
    let [run] = files_with(&state.join("shell"), "run").try_into().unwrap();
    let mut record: Value = serde_json::from_slice(&fs::read(&run).unwrap()).unwrap();
    record["started_ms"] = json!(record["started_ms"].as_u64().unwrap() - by.as_millis() as u64);
    fs::write(&run, record.to_string()).unwrap();
    age(&run, by);
}

#[test]
fn a_command_running_longer_than_ten_minutes_keeps_the_edit_marks_it_needs() {
    let mut f = Fixture::new();
    f.starts_with_a_clock_of_its_own();
    let old = f.state_dir().join("shell/edits/1");
    let edits = f.state_dir().join("shell/edits");
    owner_only(&old, &[&old, &edits, &f.state_dir().join("shell")]);
    let (held, command) = f.start_held(ALICE, "alice-1", "printf mine > mine.txt");
    f.claude_writes(BOB, "bob-1", "a.txt", "Bob's line\n");
    f.lets_time_pass_until("an old folder is removed", || !old.exists());
    held.release();

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["mine.txt"]);
    assert_eq!(f.credited(BOB, "Write"), ["a.txt"]);
}

#[test]
fn marks_left_while_no_coordinator_ran_are_removed_by_the_next() {
    let mut f = Fixture::new();
    f.stop();
    leave_finished_edit_marks(&f.state_dir(), &f.work());
    let pre = f.write_event(BOB, "PreToolUse", "bob-1", "b.txt", "Bob's line\n");
    assert_eq!(f.edit_marks().len(), A_BUSY_MINUTE + 1, "{pre:?}");

    f.starts_with_a_clock_of_its_own();
    f.lets_time_pass_until("the finished marks are removed", || {
        f.edit_marks().len() == 1
    });
    let [open] = f.edit_marks().try_into().unwrap();
    let open: Value = serde_json::from_slice(&fs::read(open).unwrap()).unwrap();
    assert_eq!(open["session_id"], format!("claude-code.{BOB}"));
    assert_eq!(open["finished_ms"], Value::Null);
}

#[test]
fn a_command_older_than_a_shell_calls_lifetime_is_credited_with_nothing() {
    let f = Fixture::new();
    let (held, command) = f.start_held(ALICE, "alice-1", "printf mine > mine.txt");
    backdate_running_command(&f.state_dir(), Duration::from_secs(3 * 60 * 60));
    held.release();

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(f.credited(ALICE, "Bash").is_empty());
}

impl Fixture {
    fn bobs_post_hook_meets<T: Send + 'static>(
        &mut self,
        meanwhile: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        self.stop();
        let socket = self.state_dir().join("daemon.sock");
        let _ = fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        let coordinator = std::thread::spawn(move || {
            let mut incoming = listener.incoming().map(Result::unwrap);
            let _connection = incoming
                .find(|caller| {
                    langspan::protocol::read_frame(caller)
                        .is_ok_and(|frame| String::from_utf8_lossy(&frame).contains("workspace-op"))
                })
                .unwrap();
            meanwhile()
        });
        self.write_event(BOB, "PostToolUse", "bob-1", "a.txt", "Bob's line\n");
        let _ = fs::remove_file(&socket);
        coordinator.join().unwrap()
    }
}

#[test]
fn an_edits_mark_is_finished_before_the_coordinator_can_end_its_hold() {
    let mut f = Fixture::new();
    f.claude_reads(BOB, "bob-1-read", "a.txt");
    let pre = f.write_event(BOB, "PreToolUse", "bob-1", "a.txt", "Bob's line\n");
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    let open = f.state_dir().join("shell/edits/open");
    let unfinished = move || fs::read_dir(&open).unwrap().count();
    assert_eq!(unfinished(), 1);
    fs::write(f.work().join("a.txt"), "Bob's line\n").unwrap();
    assert_eq!(f.bobs_post_hook_meets(unfinished), 0);
}

#[test]
fn a_shell_write_during_an_edits_post_hook_is_not_taken_for_the_edits() {
    let mut f = Fixture::new();
    let (held, command) = f.start_held(ALICE, "alice-1", "true");
    f.claude_reads(BOB, "bob-1-read", "a.txt");
    let pre = f.write_event(BOB, "PreToolUse", "bob-1", "a.txt", "Bob's line\n");
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    fs::write(f.work().join("a.txt"), "Bob's line\n").unwrap();

    let work = f.work();
    f.bobs_post_hook_meets(move || {
        fs::write(work.join("a.txt"), "Bob's line\nshell\n").unwrap();
    });
    f.start(&[]);
    held.release();

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert!(
        !post.detail.contains("to another session's edit"),
        "{post:?}"
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
}

const A_BUSY_MINUTE: usize = 6_000;

fn owner_only(made: &Path, folders: &[&Path]) {
    fs::create_dir_all(made).unwrap();
    for folder in folders {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

fn leave_finished_edit_marks(state: &Path, work: &Path) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let edits = state.join("shell/edits");
    let folder = edits.join((now / 10_000).to_string());
    owner_only(&folder, &[&folder, &edits, &state.join("shell")]);
    let mark = json!({
        "session_id": "busy", "workspace": work, "started_ms": now,
        "finished_ms": now, "files": {},
    })
    .to_string();
    for n in 0..A_BUSY_MINUTE {
        let path = folder.join(format!("busy-{n}.json"));
        fs::write(&path, &mark).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn an_edit_after_a_busy_minute_is_marked_and_the_command_keeps_its_own_change() {
    let f = Fixture::new();
    let (held, command) = f.start_held(ALICE, "alice-1", "printf mine > mine.txt");
    leave_finished_edit_marks(&f.state_dir(), &f.work());
    f.claude_writes(BOB, "bob-1", "b.txt", "Bob's line\n");
    assert_eq!(
        f.edit_marks().len(),
        A_BUSY_MINUTE + 1,
        "Bob's edit left no mark"
    );
    held.release();

    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["mine.txt"]);
    assert_eq!(f.credited(BOB, "Write"), ["b.txt"]);
}

#[test]
fn a_file_a_session_creates_is_its_own_to_edit_again_and_commit() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "tests/created.rs", "fn alice() {}\n");
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nBob's line\n");

    let edit = f.try_edit(
        ALICE,
        "alice-2",
        "tests/created.rs",
        "fn alice() {}",
        "fn alice() { 1 }",
    );
    assert_eq!(edit.coverage, "admitted", "{edit:?}");
    assert!(edit.detail.contains("source version current"), "{edit:?}");

    let ran = f.commit_mine(ALICE, "alice-3", "Alice: created");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let head = f.head_files();
    assert!(head.starts_with("Alice: created\n"), "{head}");
    assert!(
        head.contains("tests/created.rs") && !head.contains("b.txt"),
        "{head}"
    );
    assert_eq!(
        git(&f.work(), &["show", "HEAD:tests/created.rs"]),
        "fn alice() { 1 }\n"
    );
    assert_eq!(f.status(), " M b.txt\n");
}

#[test]
fn a_file_a_session_creates_and_reformats_is_its_own_to_edit_again_and_commit() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "tests/created.rs", "fn alice(x,y) {}\n");
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");

    let post = f.run_shell(
        ALICE,
        "alice-2",
        &f.formatter(&["tests/created.rs", "b.txt"]),
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["tests/created.rs"]);

    let edit = f.try_edit(
        ALICE,
        "alice-3",
        "tests/created.rs",
        "fn alice(x, y) {}",
        "fn alice(x, y) { x }",
    );
    assert_eq!(edit.coverage, "admitted", "{edit:?}");
    assert!(edit.detail.contains("source version current"), "{edit:?}");

    let ran = f.commit_mine(ALICE, "alice-4", "Alice: created");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let head = f.head_files();
    assert!(
        head.contains("tests/created.rs") && !head.contains("b.txt"),
        "{head}"
    );
    assert_eq!(
        git(&f.work(), &["show", "HEAD:tests/created.rs"]),
        "fn alice(x, y) { x }\n"
    );
    assert_eq!(f.status(), " M b.txt\n");
}

#[test]
fn a_file_a_session_creates_stays_its_own_when_its_formatter_overlaps_another_edit() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "tests/created.rs", "fn alice(x,y) {}\n");
    let (held, command) = f.start_held(
        ALICE,
        "alice-2",
        &f.formatter(&["tests/created.rs", "b.txt"]),
    );
    f.claude_writes(BOB, "bob-1", "b.txt", "b line\nfn bob(x,y) {}\n");
    held.release();
    let post = f.claude_bash(ALICE, "PostToolUse", "alice-2", &command);
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["tests/created.rs"]);

    let edit = f.try_edit(
        ALICE,
        "alice-3",
        "tests/created.rs",
        "fn alice(x, y) {}",
        "fn alice(x, y) { x }",
    );
    assert_eq!(edit.coverage, "admitted", "{edit:?}");
    assert!(edit.detail.contains("source version current"), "{edit:?}");

    let ran = f.commit_mine(ALICE, "alice-4", "Alice: created");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let head = f.head_files();
    assert!(
        head.contains("tests/created.rs") && !head.contains("b.txt"),
        "{head}"
    );
    assert_eq!(
        git(&f.work(), &["show", "HEAD:tests/created.rs"]),
        "fn alice(x, y) { x }\n"
    );
    assert_eq!(f.status(), " M b.txt\n");
}

const LIB: &str = "pub fn shared() -> u32 {\n    1\n}\n\npub fn middle() -> u32 {\n    2\n}\n\npub fn end() -> u32 {\n    3\n}\n";

fn cargo_package(f: &Fixture) {
    let work = f.work();
    fs::write(
        work.join("Cargo.toml"),
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(work.join(".gitignore"), "/target\nCargo.lock\n").unwrap();
    fs::create_dir_all(work.join("src")).unwrap();
    fs::write(work.join("src/lib.rs"), LIB).unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "package"]);
}

fn cargo_fmt() -> String {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    format!("'{cargo}' fmt --all")
}

#[test]
fn cargo_fmt_during_another_sessions_command_keeps_each_sessions_lines_its_own() {
    let f = Fixture::new();
    cargo_package(&f);
    f.claude_reads(ALICE, "alice-read", "src/lib.rs");
    let edit = f.try_edit(
        ALICE,
        "alice-1",
        "src/lib.rs",
        "    1\n}\n",
        "    1\n}\n\npub fn alice(x:u32,y:u32)->u32{x+y}\n",
    );
    assert_eq!(edit.coverage, "admitted", "{edit:?}");
    f.claude_reads(BOB, "bob-read", "src/lib.rs");
    let edit = f.try_edit(
        BOB,
        "bob-1",
        "src/lib.rs",
        "    3\n}\n",
        "    3\n}\n\npub fn bob(first_argument: u32, second_argument: u32, third_argument: u32, fourth_argument: u32) -> u32 {\nlet z = first_argument;\n      z\n}\n",
    );
    assert_eq!(edit.coverage, "admitted", "{edit:?}");
    f.claude_writes(
        ALICE,
        "alice-2",
        "tests/alice.rs",
        "#[test]\nfn alice_test(){assert_eq!(1,1);}\n",
    );
    f.claude_writes(
        BOB,
        "bob-2",
        "tests/bob.rs",
        "#[test]\nfn bob_test(){\nlet first = 1; let second = 2;\n        assert_eq!(first,second-1);}\n",
    );

    let (bob, bob_command) = f.start_held(BOB, "bob-3", "true");
    let post = f.run_held_shell(ALICE, "alice-3", &cargo_fmt());
    let lib = fs::read_to_string(f.work().join("src/lib.rs")).unwrap();
    let alice_fn = "pub fn alice(x: u32, y: u32) -> u32 {\n    x + y\n}\n";
    let bob_fn = "pub fn bob(\n    first_argument: u32,\n    second_argument: u32,\n    third_argument: u32,\n    fourth_argument: u32,\n) -> u32 {\n    let z = first_argument;\n    z\n}\n";
    assert!(lib.contains(alice_fn) && lib.contains(bob_fn), "{lib}");
    let bob_test = "#[test]\nfn bob_test() {\n    let first = 1;\n    let second = 2;\n    assert_eq!(first, second - 1);\n}\n";
    assert_eq!(
        fs::read_to_string(f.work().join("tests/bob.rs")).unwrap(),
        bob_test
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert_eq!(f.credited(ALICE, "Bash"), ["tests/alice.rs"]);
    assert!(
        post.detail
            .contains("2 of them keep the authors of the lines the command only reformatted"),
        "{post:?}"
    );
    bob.release();
    f.claude_bash(BOB, "PostToolUse", "bob-3", &bob_command);

    let ran = f.commit_mine(ALICE, "alice-4", "Alice: formatted");
    assert!(ran.status.success(), "{}", said(&ran));
    let head = f.head_files();
    assert!(
        head.contains("src/lib.rs")
            && head.contains("tests/alice.rs")
            && !head.contains("tests/bob.rs"),
        "{head}"
    );
    assert_eq!(
        git(&f.work(), &["show", "HEAD:src/lib.rs"]),
        LIB.replacen("    1\n}\n", &format!("    1\n}}\n\n{alice_fn}"), 1)
    );
    assert_eq!(
        git(&f.work(), &["show", "HEAD:tests/alice.rs"]),
        "#[test]\nfn alice_test() {\n    assert_eq!(1, 1);\n}\n"
    );

    let ran = f.commit_mine(BOB, "bob-4", "Bob: formatted");
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(git(&f.work(), &["show", "HEAD:src/lib.rs"]), lib);
    assert_eq!(git(&f.work(), &["show", "HEAD:tests/bob.rs"]), bob_test);
    assert_eq!(f.status(), "");
}

#[test]
fn a_new_file_another_sessions_formatter_reformats_stays_its_writers() {
    let f = Fixture::new();
    cargo_package(&f);
    f.claude_writes(
        BOB,
        "bob-1",
        "tests/bob.rs",
        "#[test]\nfn bob_test(){assert_eq!(1,1);}\n",
    );
    let post = f.run_held_shell(ALICE, "alice-1", &cargo_fmt());
    assert_eq!(
        fs::read_to_string(f.work().join("tests/bob.rs")).unwrap(),
        "#[test]\nfn bob_test() {\n    assert_eq!(1, 1);\n}\n"
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(f.credited(ALICE, "Bash").is_empty());

    let ran = f.commit_mine(ALICE, "alice-2", "Alice: nothing of hers");
    assert!(
        said(&ran).contains("Nothing of this session's is uncommitted"),
        "{}",
        said(&ran)
    );
    assert!(f.head_files().starts_with("package\n"));
    let ran = f.commit_mine(BOB, "bob-2", "Bob: formatted");
    assert!(ran.status.success(), "{}", said(&ran));
    assert!(f.head_files().contains("tests/bob.rs"));
    assert_eq!(f.status(), "");
}

#[test]
fn a_token_change_during_another_sessions_command_is_credited_to_no_session() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "a.txt", "a line\nlet total = 1;\n");
    let (bob, bob_command) = f.start_held(BOB, "bob-1", "true");
    let scratch = f.base.join("renamed");
    let post = f.run_shell(
        ALICE,
        "alice-2",
        &format!(
            "for f in a.tx*; do sed 's/total/sum/' $f > '{0}' && printf 'sum;\\n' >> '{0}' && cat '{0}' > $f; done",
            scratch.display()
        ),
    );
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "a line\nlet sum = 1;\nsum;\n"
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(f.credited(ALICE, "Bash").is_empty());
    assert!(!post.detail.contains("keep the authors"), "{post:?}");
    bob.release();
    f.claude_bash(BOB, "PostToolUse", "bob-1", &bob_command);

    let ran = f.commit_mine(ALICE, "alice-3", "Alice: renamed");
    assert!(
        said(&ran).contains("a.txt (no session's)"),
        "{}",
        said(&ran)
    );
    assert_eq!(f.head_files(), "start\n\na.txt\nb.txt\n");
    assert_eq!(f.status(), " M a.txt\n");
}

#[test]
fn the_same_shell_change_made_again_after_a_revert_is_still_the_sessions() {
    let f = Fixture::new();
    let command = "for f in a.txt; do printf 'more\\n' >> $f; done";
    let post = f.run_shell(ALICE, "alice-1", command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    f.claude_reads(ALICE, "alice-read", "a.txt");
    let revert = f.try_edit(ALICE, "alice-2", "a.txt", "a line\nmore\n", "a line\n");
    assert_eq!(revert.coverage, "admitted", "{revert:?}");
    let post = f.run_shell(ALICE, "alice-3", command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");

    let ran = f.commit_mine(ALICE, "alice-4", "Alice: more");
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "a line\nmore\n");
    assert_eq!(f.status(), "");
}

fn sed_command(f: &Fixture, file: &str, script: &str) -> String {
    format!(
        "for f in {file}; do sed '{script}' $f > '{0}' && cat '{0}' > $f; done",
        f.base.join("rewritten").display()
    )
}

fn a_whitespace_change_that_matters_is_not_its_writers(
    file: &str,
    written: &str,
    script: &str,
    changed: &str,
) {
    for overlapped in [false, true] {
        let f = Fixture::new();
        f.claude_writes(BOB, "bob-1", file, written);
        let bob_command = overlapped.then(|| f.start_held(BOB, "bob-2", "true"));
        let post = f.run_shell(ALICE, "alice-1", &sed_command(&f, file, script));
        assert_eq!(fs::read_to_string(f.work().join(file)).unwrap(), changed);
        assert_eq!(post.coverage, "contested", "{overlapped}: {post:?}");
        assert!(
            !post.detail.contains("keep the authors"),
            "{overlapped}: {post:?}"
        );
        assert!(f.credited(ALICE, "Bash").is_empty(), "{overlapped}");
        if let Some((bob, command)) = bob_command {
            bob.release();
            f.claude_bash(BOB, "PostToolUse", "bob-2", &command);
        }

        let ran = f.commit_mine(BOB, "bob-3", "Bob: his file");
        assert!(!ran.status.success(), "{overlapped}: {}", said(&ran));
        assert!(said(&ran).contains(file), "{overlapped}: {}", said(&ran));
        assert_eq!(f.head_files(), "start\n\na.txt\nb.txt\n", "{overlapped}");
        assert_eq!(fs::read_to_string(f.work().join(file)).unwrap(), changed);
    }
}

#[test]
fn reindenting_another_sessions_python_block_is_not_credited_to_its_writer() {
    a_whitespace_change_that_matters_is_not_its_writers(
        "app.py",
        "def run(ready):\n    if ready:\n        start()\n    finish()\n",
        "s/^    finish/        finish/",
        "def run(ready):\n    if ready:\n        start()\n        finish()\n",
    );
}

#[test]
fn reindenting_another_sessions_yaml_list_is_not_credited_to_its_writer() {
    a_whitespace_change_that_matters_is_not_its_writers(
        "config.yml",
        "defaults:\n  retries: 3\nports:\n  - 80\n",
        "3,4s/^/  /",
        "defaults:\n  retries: 3\n  ports:\n    - 80\n",
    );
}

#[test]
fn respacing_a_string_in_another_sessions_rust_is_not_credited_to_its_writer() {
    a_whitespace_change_that_matters_is_not_its_writers(
        "src/greet.rs",
        "pub fn greet() -> &'static str {\n    \"hello world\"\n}\n",
        "s/hello world/hello  world/",
        "pub fn greet() -> &'static str {\n    \"hello  world\"\n}\n",
    );
}

#[test]
fn rewrapping_a_call_in_another_sessions_python_keeps_its_writer() {
    let f = Fixture::new();
    f.claude_writes(
        BOB,
        "bob-1",
        "app.py",
        "def run():\n    result = compute(first_argument, second_argument)\n    return result\n",
    );
    let wrapped = "def run():\n    result = compute(\n        first_argument, second_argument\n    )\n    return result\n";
    let post = f.run_shell(
        ALICE,
        "alice-1",
        &sed_command(
            &f,
            "app.py",
            "s/compute(first_argument, second_argument)/compute(\\\n        first_argument, second_argument\\\n    )/",
        ),
    );
    assert_eq!(
        fs::read_to_string(f.work().join("app.py")).unwrap(),
        wrapped
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail
            .contains("1 of them keep the authors of the lines the command only reformatted"),
        "{post:?}"
    );
    assert!(f.credited(ALICE, "Bash").is_empty());

    let ran = f.commit_mine(BOB, "bob-2", "Bob: wrapped");
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(git(&f.work(), &["show", "HEAD:app.py"]), wrapped);
    assert_eq!(f.status(), "");
}
