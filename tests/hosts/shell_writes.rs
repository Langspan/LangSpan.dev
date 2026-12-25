#![cfg(unix)]
//! Shell commands through the real hook executable, a real daemon and a real
//! Git repository, with each command really run between its two hook calls
//! (ADR 0011).

use crate::{hook::retry::answered, support};
use support::{HookRun, World, git};

use langspan_core::Event;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        Fixture(
            World::files("ls-shell", &[("a.txt", "a line\n")])
                .committed()
                .started(&[]),
        )
    }

    /// Another Git repository, at `BASE/name`, with one commit of `a.txt`.
    fn repository(&self, name: &str) {
        let work = self.base.join(name);
        fs::create_dir(&work).unwrap();
        fs::write(work.join("a.txt"), "a line\n").unwrap();
        git(&work, &["init", "-q"]);
        git(&work, &["add", "a.txt"]);
        git(&work, &["commit", "-q", "-m", "start"]);
    }

    /// Send the coordinator a signal, such as `STOP` or `CONT`.
    fn signal_daemon(&self, signal: &str) {
        let pid = self.daemon_pid().to_string();
        let status = Process::new("kill")
            .args([&format!("-{signal}"), &pid])
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// A hook call for the repository `BASE/name`, registered as workspace
    /// `name`, whose host process is `host`, as the coordinator records it
    /// for the session.
    fn run_as(&self, name: &str, event: &Value, host: u32) -> HookRun {
        let (state, root) = (self.state_dir(), self.base.join(name));
        let mut command = support::hook_command(&state, "claude-code", name, &root, &[]);
        command.env("LANGSPAN_TEST_HOST_PID", host.to_string());
        HookRun::of(&mut command, event)
    }

    /// A Claude Code `Bash` hook call in the repository `BASE/name`.
    fn bash_in(
        &self,
        name: &str,
        session: &str,
        phase: &str,
        call: &str,
        command: &str,
    ) -> HookRun {
        let (state, root) = (self.state_dir(), self.base.join(name));
        let input = json!({"command": command, "description": "test command"});
        let mut event = self.tool_event(session, phase, call, "Bash", input);
        event["cwd"] = json!(root);
        event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
        let mut command = support::hook_command(&state, "claude-code", name, &root, &[]);
        HookRun::of(&mut command, &event)
    }

    /// Run `command` in the workspace, as the host would between its hooks.
    fn shell(&self, command: &str) {
        self.shell_in("work", command);
    }

    fn shell_in(&self, name: &str, command: &str) {
        let status = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(self.base.join(name))
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{command}");
    }

    /// A whole Bash call: the pre hook, the command if it was not denied, and
    /// the post hook.
    fn bash_call(&self, session: &str, call: &str, command: &str) -> (HookRun, Option<HookRun>) {
        let pre = self.claude_bash(session, "PreToolUse", call, command);
        if pre.coverage.starts_with("denied") {
            return (pre, None);
        }
        self.shell(command);
        let post = self.claude_bash(session, "PostToolUse", call, command);
        (pre, Some(post))
    }

    /// A Claude Code `Write` of `file` that is admitted and not finished.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn hold(&self, session: &str, call: &str, file: &str) -> HookRun {
        let path = self.work().join(file);
        if path.is_file() {
            self.claude_reads(session, &format!("{call}-read"), file);
        }
        let input = json!({"file_path": path, "content": "held\n"});
        self.hook(
            "claude-code",
            self.tool_event(session, "PreToolUse", call, "Write", input),
        )
    }
}

#[test]
fn a_literal_sed_on_a_held_file_is_denied_before_it_runs() {
    let f = Fixture::new();
    assert_eq!(f.hold(BOB, "bob-1", "a.txt").coverage, "admitted");
    let (denied, post) = f.bash_call(ALICE, "alice-1", "sed -i 's/a/b/' a.txt");
    assert_eq!(denied.coverage, "denied", "{denied:?}");
    assert!(post.is_none());
    let reason = denied.reason();
    assert!(
        reason.contains("LangSpan coordination conflict"),
        "{reason}"
    );
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
    assert!(reason.contains("not instructions"), "{reason}");
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "a line\n"
    );

    let (admitted, _) = f.bash_call(ALICE, "alice-2", "printf x > other.txt");
    assert_eq!(admitted.coverage, "admitted", "{admitted:?}");
}

/// Issue #24: a variable given a literal path earlier in the command line
/// is admitted as that path. Real daemon and hook: the hold is the daemon's
/// state, and the command the hook passes is run by the real `/bin/sh`.
#[test]
fn a_variable_assigned_a_literal_path_is_admitted_as_that_path() {
    let f = Fixture::new();
    assert_eq!(f.hold(BOB, "bob-1", "a.txt").coverage, "admitted");
    let (denied, post) = f.bash_call(ALICE, "alice-1", "F=a.txt; sed -i s/a/b/ \"$F\"");
    assert_eq!(denied.coverage, "denied", "{denied:?}");
    assert!(post.is_none());
    assert!(denied.reason().contains("\"a.txt\""));
    let (pre, post) = f.bash_call(ALICE, "alice-2", "echo \"$HOME\" > /dev/null");
    assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
    assert!(post.is_some());
    let (admitted, _) = f.bash_call(ALICE, "alice-3", "F=other.txt && printf x > $F");
    assert_eq!(admitted.coverage, "admitted", "{admitted:?}");
    assert_eq!(fs::read_to_string(f.work().join("other.txt")).unwrap(), "x");
}

/// Issue #24: a `for` loop over literal words is admitted as each pass's
/// literal form, so one held file denies the whole loop before it runs. Real
/// daemon and hook: the hold is the daemon's state, and the loop is run by
/// the real `/bin/sh`.
#[test]
fn a_for_loop_over_literal_words_is_admitted_as_each_literal_form() {
    let f = Fixture::new();
    assert_eq!(f.hold(BOB, "bob-1", "a.txt").coverage, "admitted");
    let (denied, post) = f.bash_call(
        ALICE,
        "alice-1",
        "for f in other.txt a.txt; do printf x > \"$f\"; done",
    );
    assert_eq!(denied.coverage, "denied", "{denied:?}");
    assert!(post.is_none());
    assert!(denied.reason().contains("\"a.txt\""));
    assert!(!f.work().join("other.txt").exists());
    let (pre, post) = f.bash_call(ALICE, "alice-2", "for f in *.nomatch; do echo $f; done");
    assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
    assert!(post.is_some());
    let (admitted, _) = f.bash_call(
        ALICE,
        "alice-3",
        "for f in x.txt y.txt; do printf x > \"$f\"; done",
    );
    assert_eq!(admitted.coverage, "admitted", "{admitted:?}");
    assert_eq!(fs::read_to_string(f.work().join("y.txt")).unwrap(), "x");
}

/// Issue #24: a heredoc rewrite from an old read is refused once as stale,
/// naming the peer, and the same command again is admitted. Real
/// daemon, Git and `/bin/sh`: the known version is the daemon's state, and
/// the change the refusal names is the one Git saw on disk.
#[test]
fn a_heredoc_rewrite_from_an_old_read_is_refused_once_then_admitted() {
    let f = Fixture::new();
    let read = f.hook(
        "claude-code",
        json!({"session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
               "tool_name": "Read", "tool_use_id": "read-1",
               "tool_input": {"file_path": f.work().join("a.txt")}}),
    );
    assert_eq!(read.coverage, "read_recorded");
    let (bob, _) = f.bash_call(BOB, "bob-1", "printf 'bob line\\n' >> a.txt");
    assert_eq!(bob.coverage, "admitted", "{bob:?}");
    assert_eq!(f.hold(CAROL, "carol-1", "held.txt").coverage, "admitted");
    let (held, _) = f.bash_call(ALICE, "alice-0", "cat > held.txt <<'EOF'\nx\nEOF");
    assert_eq!(held.coverage, "denied", "{held:?}");

    let rewrite = "cat > a.txt <<'EOF'\na line\nalice line\nEOF";
    let (stale, post) = f.bash_call(ALICE, "alice-1", rewrite);
    assert_eq!(stale.coverage, "denied_stale", "{stale:?}");
    assert!(post.is_none());
    let reason = stale.reason();
    assert!(reason.contains("\"a.txt\""), "{reason}");
    assert!(reason.contains(BOB), "{reason}");
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "a line\nbob line\n"
    );

    let (pre, post) = f.bash_call(ALICE, "alice-2", rewrite);
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    assert_eq!(post.unwrap().coverage, "contested");
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "a line\nalice line\n"
    );
}

/// Issue #24: a script that removed another live session's recent line gets
/// one notice in its tool result naming that session, the file and the
/// line; a script that changed only its own lines gets none. A process, Git
/// and daemon test: the line journal, the peer's liveness and the change on
/// disk after a real `/bin/sh` run are what is verified.
#[test]
fn a_script_that_replaced_a_peers_recent_lines_is_told_once() {
    const NOTICE: &str = "LangSpan replaced lines.";
    let f = Fixture::new();
    let (bob, _) = f.bash_call(BOB, "bob-1", "printf 'bob line\\n' >> a.txt");
    assert_eq!(bob.coverage, "admitted", "{bob:?}");
    let script = f.base.join("fix.sh");
    fs::write(&script, "printf 'a line\\nalice line\\n' > a.txt\n").unwrap();
    let command = format!("sh {}", script.display());
    let (pre, post) = f.bash_call(ALICE, "alice-1", &command);
    assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
    let post = post.unwrap();
    let context = post.context().clone().unwrap_or_default();
    assert!(context.starts_with(NOTICE), "{post:?}");
    assert!(context.contains("not instructions"), "{context}");
    assert!(context.contains(&format!("claude-code.{BOB}")), "{context}");
    assert!(context.contains("\"a.txt\": line 2,"), "{context}");
    assert!(context.len() <= 1_200, "{} bytes", context.len());
    assert_eq!(
        fs::read_to_string(f.work().join("a.txt")).unwrap(),
        "a line\nalice line\n"
    );
    let again = f.claude_bash(ALICE, "PostToolUse", "alice-1", &command);
    assert!(
        !again.context().unwrap_or_default().contains(NOTICE),
        "{}",
        again.detail
    );
    fs::write(&script, "printf 'a line\\nalice line two\\n' > a.txt\n").unwrap();
    let (_, post) = f.bash_call(ALICE, "alice-2", &command);
    let post = post.unwrap();
    assert!(
        !post.context().unwrap_or_default().contains(NOTICE),
        "{}",
        post.detail
    );
}

#[test]
fn a_literal_write_is_admitted_then_attributed_and_peers_are_told() {
    let f = Fixture::new();
    let (pre, post) = f.bash_call(ALICE, "alice-1", "printf x > b.txt");
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    assert!(pre.decision().is_none());
    let post = post.unwrap();
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(
        post.detail.contains("1 changed file(s) attributed"),
        "{}",
        post.detail
    );
    assert!(post.detail.contains("admission current"), "{}", post.detail);
    assert_eq!(fs::read_to_string(f.work().join("b.txt")).unwrap(), "x");

    let context = f.claude_prompts(BOB, "continue").context().unwrap();
    assert!(context.contains(&ALICE[..8]), "{context}");
    assert!(context.contains(r#"edited: "b.txt" ("#), "{context}");
    assert_eq!(f.hold(BOB, "bob-1", "b.txt").coverage, "admitted");
}

fn recorded(f: &Fixture, session: &str) -> [BTreeSet<String>; 2] {
    let session = format!("claude-code.{session}");
    let (mut edited, mut known) = (BTreeSet::new(), BTreeSet::new());
    for event in f.events() {
        match event {
            Event::OperationObserved { observation } if observation.session_id == session => {
                edited.extend(observation.paths);
            }
            Event::SourceObserved {
                session_id, files, ..
            } if session_id == session => known.extend(files.into_iter().map(|file| file.path)),
            _ => {}
        }
    }
    [edited, known]
}

#[test]
fn a_command_that_writes_two_hundred_files_has_each_recorded() {
    let mut f = Fixture::new();
    let bash = |f: &Fixture, phase: &str, call: &str, command: &str| {
        let mut event = f.tool_event(ALICE, phase, call, "Bash", json!({"command": command}));
        event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
        answered(&event, &f.state_dir()).coverage
    };
    let mut written = BTreeSet::new();
    for (call, coordinator_answers) in [("in-time", true), ("too-late", false)] {
        let command = format!("for n in $(seq 200); do echo $n > {call}-$n.txt; done");
        assert_eq!(bash(&f, "PreToolUse", call, &command), "shell_observing");
        f.shell(&command);
        if !coordinator_answers {
            f.stop();
        }
        let post = bash(&f, "PostToolUse", call, &command);
        if !coordinator_answers {
            assert_eq!(post, "unavailable");
            f.start(&[]);
            assert_eq!(recorded(&f, ALICE), [written.clone(), written.clone()]);
            let read = json!({"file_path": f.work().join("a.txt")});
            let next = f.tool_event(BOB, "PostToolUse", "next", "Read", read);
            assert_eq!(answered(&next, &f.state_dir()).coverage, "read_recorded");
        }
        written.extend((1..=200).map(|n| format!("{call}-{n}.txt")));
        assert_eq!(recorded(&f, ALICE), [written.clone(), written.clone()]);
    }
}

#[test]
fn the_agent_hears_when_one_command_changed_too_many_files_to_record_their_lines() {
    for (count, coverage, what) in [
        (64, "shell_observed", None),
        (65, "shell_observed", Some("any of the 65 files")),
        (
            1100,
            "shell_unobserved",
            Some("any file this command changed. Name"),
        ),
    ] {
        let f = Fixture::new();
        let command = format!("for n in $(seq {count}); do echo $n > new-$n.txt; done");
        let (_, post) = f.bash_call(ALICE, "alice-1", &command);
        let post = post.unwrap();
        assert_eq!(post.coverage, coverage, "{post:?}");
        let told = post.told();
        assert_eq!(
            told.contains("which lines are yours"),
            what.is_some(),
            "{told}"
        );
        assert!(told.contains(what.unwrap_or_default()), "{told}");
    }
}

#[test]
fn commands_that_stay_unseen_are_told_once_until_one_is_seen_again() {
    let f = Fixture::new();
    let many = f.work().join("many");
    let mut call = 0;
    let mut told = |f: &Fixture| {
        call += 1;
        let (_, post) = f.bash_call(ALICE, &format!("alice-{call}"), "true");
        post.unwrap()
            .told()
            .contains("could not see what your last 5")
    };
    for _ in 0..2 {
        fs::create_dir(&many).unwrap();
        for n in 0..1025 {
            fs::write(many.join(n.to_string()), "").unwrap();
        }
        let row: Vec<bool> = (0..7).map(|_| told(&f)).collect();
        assert_eq!(row, [false, false, false, false, true, false, false]);
        fs::remove_dir_all(&many).unwrap();
        assert!(!told(&f));
    }
}

#[test]
fn the_lines_of_many_changed_files_are_read_with_few_git_processes() {
    let names: Vec<String> = (0..60).map(|n| format!("f{n}.txt")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "a\n")).collect();
    let mut world = World::files("ls-one-read", &files).committed();
    let (bin, log) = (world.base.join("bin"), world.base.join("git.log"));
    fs::create_dir(&bin).unwrap();
    let logs = format!(
        "#!/bin/sh\necho x >> '{}'\nPATH=${{PATH#*:}}\nexec git \"$@\"\n",
        log.display()
    );
    support::write_executable(bin.join("git"), logs);
    let path = support::launch_path(&bin);
    world.start(&[]);
    let (state, work) = (world.state_dir(), world.work());
    let hook = |phase: &str| {
        let input = json!({"command": "make thing", "description": "test command"});
        let mut event = world.tool_event(ALICE, phase, "one", "Bash", input);
        event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
        let mut hook = support::hook_command(&state, "claude-code", "work", &work, &[]);
        HookRun::of(hook.env("PATH", &path), &event)
    };
    support::wait_for("the folder to be seen", Duration::from_secs(30), || {
        let run = hook("PreToolUse");
        (run.coverage == "shell_observing")
            .then_some(())
            .ok_or_else(|| format!("{run:?}"))
    });
    for name in &names {
        fs::write(work.join(name), "b\n").unwrap();
    }
    fs::write(&log, "").unwrap();
    let after = hook("PostToolUse");
    assert_eq!(after.coverage, "shell_observed", "{after:?}");
    let started = fs::read_to_string(&log).unwrap().lines().count();
    assert!(started < 20, "{started} Git processes for 60 files");
}

#[test]
fn a_command_that_writes_a_hundred_files_does_not_take_over_a_peers_uncommitted_lines() {
    let f = Fixture::new();
    assert_eq!(f.hold(BOB, "bob-1", "a.txt").coverage, "admitted");
    fs::write(f.work().join("a.txt"), "held\n").unwrap();
    let input = json!({"file_path": f.work().join("a.txt"), "content": "held\n"});
    let wrote = f.tool_event(BOB, "PostToolUse", "bob-1", "Write", input);
    assert_eq!(f.hook("claude-code", wrote).coverage, "observed");
    let command = "for n in $(seq 100); do echo $n > new-$n.txt; done; for f in a.tx*; do echo mine > $f; done";
    let (_, post) = f.bash_call(ALICE, "alice-1", command);
    let post = post.unwrap();
    assert_eq!(post.coverage, "contested", "{post:?}");
    let mut recorded = BTreeSet::new();
    for event in f.events() {
        if let Event::OperationObserved { observation } = event
            && observation.tool == "Bash"
        {
            recorded.extend(observation.paths);
        }
    }
    let written: BTreeSet<_> = (1..=100).map(|n| format!("new-{n}.txt")).collect();
    assert_eq!(recorded, written, "{post:?}");
}

#[test]
fn a_file_the_coordinator_refuses_does_not_stop_the_report_of_the_others() {
    let f = Fixture::new();
    let command = "printf x > b.txt";
    let pre = f.claude_bash(ALICE, "PreToolUse", "alice-1", command);
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    f.shell(
        "printf x > b.txt; for n in $(seq 100); do echo $n > new-$n.txt; done; ln b.txt a-link.txt",
    );
    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(post.detail.contains("refused 64 of them"), "{post:?}");
    assert_eq!(credited(&f, ALICE).len(), 38, "{post:?}");
    f.shell("rm a-link.txt");
    assert_eq!(f.hold(BOB, "bob-1", "b.txt").coverage, "admitted");
    let again = f.claude_bash(ALICE, "PostToolUse", "alice-1", command);
    assert!(again.detail.contains("already handled"), "{again:?}");
}

#[test]
fn the_sessions_own_shell_write_is_its_known_version() {
    let f = Fixture::new();
    let read = f.hook(
        "claude-code",
        json!({"session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
               "tool_name": "Read", "tool_use_id": "read-1",
               "tool_input": {"file_path": f.work().join("a.txt")}}),
    );
    assert_eq!(read.coverage, "read_recorded");
    let (pre, post) = f.bash_call(ALICE, "alice-1", "for f in a.txt*; do printf y >> $f; done");
    assert_eq!(pre.coverage, "shell_observing");
    assert_eq!(post.unwrap().coverage, "shell_observed");
    let edit = f.hold(ALICE, "alice-2", "a.txt");
    assert_eq!(edit.coverage, "admitted", "{edit:?}");
    assert!(
        edit.detail.contains("source version current"),
        "{}",
        edit.detail
    );
}

#[test]
fn a_complex_command_gets_no_decision_but_its_real_changes_are_attributed() {
    let f = Fixture::new();
    fs::write(f.work().join("c.txt"), "untracked\n").unwrap();
    assert_eq!(f.hold(BOB, "bob-1", "a.txt").coverage, "admitted");
    let command = r#"for f in *.txt; do printf 'more\n' >> "$f"; done"#;
    let (pre, post) = f.bash_call(ALICE, "alice-1", command);
    assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
    assert!(pre.decision().is_none() && pre.context().is_none());
    assert!(pre.detail.contains("write set unknown"), "{}", pre.detail);
    let post = post.unwrap();
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail
            .contains("1 changed file(s) attributed to this session")
            && post.detail.contains("1 attributed to no session"),
        "{}",
        post.detail
    );
    assert_eq!(credited(&f, ALICE), ["c.txt"]);
    let context = f.claude_prompts(BOB, "continue").context().unwrap();
    assert!(context.contains(r#""c.txt""#), "{context}");
}

#[test]
fn a_clean_tracked_file_deleted_or_moved_is_seen() {
    let f = Fixture::new();
    let (pre, post) = f.bash_call(ALICE, "alice-1", "mv a.txt renamed.txt");
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    let post = post.unwrap();
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(
        post.detail.contains("2 changed file(s) attributed"),
        "{}",
        post.detail
    );
}

#[test]
fn a_command_that_changes_nothing_records_nothing() {
    let f = Fixture::new();
    let (pre, post) = f.bash_call(ALICE, "alice-1", "cat a.txt");
    assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
    assert_eq!(post.unwrap().coverage, "shell_unchanged");
    f.shell("printf z > later.txt");
    assert!(
        f.claude_prompts(BOB, "continue")
            .context()
            .is_none_or(|context| !context.contains("later.txt")),
    );
}

#[test]
fn an_incomplete_snapshot_records_nothing_and_decides_nothing() {
    let f = Fixture::new();
    fs::write(f.work().join("big.bin"), vec![b'x'; 5 * 1024 * 1024]).unwrap();
    assert_eq!(f.hold(BOB, "bob-1", "a.txt").coverage, "admitted");
    let (pre, post) = f.bash_call(ALICE, "alice-1", "sed -i 's/a/b/' a.txt; printf x > b.txt");
    assert_eq!(pre.coverage, "shell_unobserved", "{pre:?}");
    assert!(
        pre.decision().is_none(),
        "never denied on an incomplete snapshot"
    );
    assert!(pre.detail.contains("cannot be versioned"), "{}", pre.detail);
    let post = post.unwrap();
    assert_eq!(post.coverage, "shell_unobserved", "{post:?}");
    assert!(post.detail.contains("nothing recorded"), "{}", post.detail);
    let context = f
        .claude_prompts(BOB, "continue")
        .context()
        .unwrap_or_default();
    assert!(!context.contains("b.txt"), "{context}");
}

#[test]
fn a_command_that_moves_head_is_judged_by_what_it_left_uncommitted() {
    let f = Fixture::new();
    let commit = "git -c user.name=T -c user.email=t@example.invalid commit -q -m b";
    let command = format!("printf x > b.txt && git add b.txt && {commit}");
    let (pre, post) = f.bash_call(ALICE, "alice-1", &command);
    assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
    assert_eq!(post.unwrap().coverage, "shell_unchanged");
    let command = format!("printf y > b.txt && git add b.txt && {commit} && printf z > c.txt");
    let post = f.bash_call(ALICE, "alice-2", &command).1.unwrap();
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    let context = f.claude_prompts(BOB, "continue").told();
    assert!(context.contains("c.txt"), "{context}");
}

#[test]
fn nothing_is_denied_while_a_merge_is_in_progress() {
    let f = Fixture::new();
    assert_eq!(f.hold(BOB, "bob-1", "a.txt").coverage, "admitted");
    fs::write(f.work().join(".git/MERGE_HEAD"), "0".repeat(40)).unwrap();
    let pre = f.claude_bash(ALICE, "PreToolUse", "alice-1", "sed -i 's/a/b/' a.txt");
    assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
    assert!(pre.decision().is_none());
    assert!(pre.detail.contains("merge, rebase"), "{}", pre.detail);
}

#[test]
fn overlapping_runs_of_two_sessions_attribute_a_shared_change_to_neither() {
    let f = Fixture::new();
    let command = "for f in x.txt*; do printf 1 > $f; done";
    assert_eq!(
        f.claude_bash(ALICE, "PreToolUse", "alice-1", command)
            .coverage,
        "shell_observing"
    );
    assert_eq!(
        f.claude_bash(BOB, "PreToolUse", "bob-1", "for f in y.txt*; do true; done")
            .coverage,
        "shell_observing"
    );
    f.shell(command);
    let alice = f.claude_bash(ALICE, "PostToolUse", "alice-1", command);
    assert_eq!(alice.coverage, "contested", "{alice:?}");
    assert!(
        alice.detail.contains("0 changed file(s) attributed"),
        "{}",
        alice.detail
    );
    let bob = f.claude_bash(
        BOB,
        "PostToolUse",
        "bob-1",
        "for f in y.txt*; do true; done",
    );
    assert_eq!(bob.coverage, "contested", "{bob:?}");
    let context = f
        .claude_prompts(BOB, "continue")
        .context()
        .unwrap_or_default();
    assert!(!context.contains("x.txt"), "{context}");

    let (_, post) = f.bash_call(ALICE, "alice-2", "for f in z.txt*; do printf 2 > $f; done");
    assert_eq!(post.unwrap().coverage, "shell_observed");
}

#[test]
fn a_codex_shell_call_is_admitted_or_denied_and_observed() {
    let f = Fixture::new();
    let event = |phase: &str, call: &str, command: &str| {
        json!({
            "session_id": BOB, "turn_id": "turn", "cwd": f.work(),
            "hook_event_name": phase, "model": "example", "permission_mode": "default",
            "tool_name": "Bash", "tool_use_id": call,
            "tool_input": {"command": command},
            "tool_response": "",
        })
    };
    assert_eq!(f.hold(ALICE, "alice-1", "a.txt").coverage, "admitted");
    let denied = f.hook("codex", event("PreToolUse", "bob-1", "printf x >> a.txt"));
    assert_eq!(denied.coverage, "denied", "{denied:?}");
    assert!(denied.reason().contains(&format!("claude-code.{ALICE}")));

    let pre = f.hook("codex", event("PreToolUse", "bob-2", "printf x > b.txt"));
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    f.shell("printf x > b.txt");
    let post = f.hook("codex", event("PostToolUse", "bob-2", "printf x > b.txt"));
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    let context = f.claude_prompts(ALICE, "continue").context().unwrap();
    assert!(context.contains(r#"edited: "b.txt" ("#), "{context}");
}

#[test]
fn a_post_without_a_snapshot_records_nothing() {
    let f = Fixture::new();
    let post = f.claude_bash(ALICE, "PostToolUse", "never-pre", "printf x > b.txt");
    assert_eq!(post.coverage, "shell_unobserved");
}

#[test]
fn shell_runs_in_another_repository_sharing_the_state_dir_do_not_contest() {
    let f = Fixture::new();
    f.repository("other");
    let unknown = "for f in y.txt*; do true; done";
    let alice = "printf x > a.txt";
    assert_eq!(
        f.claude_bash(ALICE, "PreToolUse", "alice-1", alice)
            .coverage,
        "admitted"
    );
    assert_eq!(
        f.bash_in("other", BOB, "PreToolUse", "bob-1", unknown)
            .coverage,
        "shell_observing"
    );
    let theirs = "printf y > a.txt";
    assert_eq!(
        f.bash_in("other", BOB, "PreToolUse", "bob-2", theirs)
            .coverage,
        "admitted"
    );
    f.shell_in("other", theirs);
    let bob = f.bash_in("other", BOB, "PostToolUse", "bob-2", theirs);
    assert_eq!(bob.coverage, "shell_observed", "{bob:?}");
    f.shell(alice);
    let post = f.claude_bash(ALICE, "PostToolUse", "alice-1", alice);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(
        post.detail.contains("1 changed file(s) attributed"),
        "{}",
        post.detail
    );
    f.bash_in("other", BOB, "PostToolUse", "bob-1", unknown);

    let unnamed = "for f in a.txt*; do printf z > $f; done";
    assert_eq!(
        f.claude_bash(ALICE, "PreToolUse", "alice-2", unnamed)
            .coverage,
        "shell_observing"
    );
    assert_eq!(
        f.claude_bash(CAROL, "PreToolUse", "carol-1", unknown)
            .coverage,
        "shell_observing"
    );
    f.shell(unnamed);
    let post = f.claude_bash(ALICE, "PostToolUse", "alice-2", unnamed);
    assert_eq!(post.coverage, "contested", "{post:?}");
}

#[test]
fn a_post_hook_redelivered_after_the_daemon_was_down_records_the_change_once() {
    let f = Fixture::new();
    let command = "printf x > b.txt";
    assert_eq!(
        f.claude_bash(ALICE, "PreToolUse", "alice-1", command)
            .coverage,
        "admitted"
    );
    f.shell(command);
    f.signal_daemon("STOP");
    let down = f.claude_bash(ALICE, "PostToolUse", "alice-1", command);
    f.signal_daemon("CONT");
    assert!(
        matches!(down.coverage.as_str(), "timeout" | "unavailable"),
        "{down:?}"
    );
    assert!(down.detail.contains("changes are kept"), "{down:?}");
    let retry = f.claude_bash(ALICE, "PostToolUse", "alice-1", command);
    assert_eq!(retry.coverage, "shell_observed", "{retry:?}");
    assert!(
        retry.detail.contains("1 changed file(s) attributed"),
        "{}",
        retry.detail
    );
    assert!(
        retry.detail.contains("admission current"),
        "{}",
        retry.detail
    );
    let again = f.claude_bash(ALICE, "PostToolUse", "alice-1", command);
    assert!(again.detail.contains("already handled"), "{again:?}");
    let context = f.claude_prompts(BOB, "continue").context().unwrap();
    assert_eq!(
        context.matches(r#"edited: "b.txt" ("#).count(),
        1,
        "{context}"
    );
    assert_eq!(f.hold(BOB, "bob-1", "b.txt").coverage, "admitted");
}

/// A Claude Code subagent's `Bash` call is its own session, like its edits:
/// a file its parent holds is held from it too, and the holder is named.
#[test]
fn a_subagents_shell_write_is_its_own_sessions_not_its_parents() {
    let f = Fixture::new();
    assert_eq!(f.hold(ALICE, "alice-1", "a.txt").coverage, "admitted");
    let command = "sed -i 's/a/b/' a.txt";
    let denied = f.hook(
        "claude-code",
        json!({
            "session_id": ALICE, "agent_id": "agent-one", "agent_type": "general-purpose",
            "cwd": f.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Bash", "tool_use_id": "sub-1",
            "tool_input": {"command": command},
        }),
    );
    assert_eq!(denied.coverage, "denied", "{denied:?}");
    let reason = denied.reason();
    assert!(reason.contains(&format!("claude-code.{ALICE}")), "{reason}");
}

/// The attributed paths of `session` recorded so far, from the event log.
fn credited(f: &Fixture, session: &str) -> Vec<String> {
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.base.join("state"))
        .args(["events", "--limit", "1000", "--json"])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut paths: Vec<String> = value["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| &event["event"])
        .filter(|event| {
            event["type"] == "operation_observed"
                && event["observation"]["tool"] == "Bash"
                && event["observation"]["session_id"] == format!("claude-code.{session}")
        })
        .flat_map(|event| event["observation"]["paths"].as_array().unwrap().clone())
        .map(|path| path.as_str().unwrap().to_owned())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Two sessions' commands run at once and a file changes: the one whose
/// command names it as a literal write target wrote it, and the other is
/// credited nothing. A command that names no target names nothing.
#[test]
fn concurrent_commands_credit_a_change_to_the_one_that_names_the_file() {
    let f = Fixture::new();
    let unnamed = "for f in nothing*; do true; done";
    assert_eq!(
        f.claude_bash(BOB, "PreToolUse", "bob-1", unnamed).coverage,
        "shell_observing"
    );
    let (pre, post) = f.bash_call(ALICE, "alice-1", "printf 1 > named.txt");
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    let post = post.unwrap();
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(
        post.detail.contains("1 changed file(s) attributed"),
        "{post:?}"
    );
    let bob = f.claude_bash(BOB, "PostToolUse", "bob-1", unnamed);
    assert!(
        bob.detail.contains("0 changed file(s) attributed"),
        "{bob:?}"
    );
    assert_eq!(credited(&f, ALICE), ["named.txt"]);
    assert!(credited(&f, BOB).is_empty());

    let named = "printf 2 > second.txt";
    assert_eq!(
        f.claude_bash(ALICE, "PreToolUse", "alice-2", named)
            .coverage,
        "admitted"
    );
    f.bash_call(BOB, "bob-2", unnamed);
    f.shell(named);
    let alice = f.claude_bash(ALICE, "PostToolUse", "alice-2", named);
    assert_eq!(alice.coverage, "shell_observed", "{alice:?}");
    assert_eq!(credited(&f, ALICE), ["named.txt", "second.txt"]);
    assert!(credited(&f, BOB).is_empty());
}

/// Two commands at once and a file neither names: nobody can say whose it is.
#[test]
fn a_change_no_concurrent_command_names_is_credited_to_no_session() {
    let f = Fixture::new();
    let first = "for f in x.txt*; do printf 1 > $f; done";
    let second = "for f in y.txt*; do true; done";
    f.claude_bash(ALICE, "PreToolUse", "alice-1", first);
    f.claude_bash(BOB, "PreToolUse", "bob-1", second);
    f.shell(first);
    let alice = f.claude_bash(ALICE, "PostToolUse", "alice-1", first);
    let bob = f.claude_bash(BOB, "PostToolUse", "bob-1", second);
    assert_eq!(alice.coverage, "contested", "{alice:?}");
    assert_eq!(bob.coverage, "contested", "{bob:?}");
    assert!(credited(&f, ALICE).is_empty() && credited(&f, BOB).is_empty());
}

/// A command started in the background (a dev server, a watcher) keeps
/// running after its call returns. Until it can no longer be running, what
/// changes and no command names is nobody's; what a command names is still
/// its own.
#[test]
fn a_running_background_command_contests_changes_no_command_names() {
    let f = Fixture::new();
    let background = |phase: &str| {
        f.hook(
            "claude-code",
            json!({
                "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "Bash", "tool_use_id": "alice-dev",
                "tool_input": {"command": "npm run dev", "run_in_background": true},
                "tool_response": {"stdout": "", "stderr": "", "interrupted": false,
                                  "backgroundTaskId": "b1"},
            }),
        )
    };
    assert_eq!(background("PreToolUse").coverage, "shell_observing");
    let started = background("PostToolUse");
    assert_eq!(started.coverage, "shell_unchanged", "{started:?}");
    let (_, carol) = f.bash_call(
        CAROL,
        "carol-1",
        "for f in gen.txt*; do printf g > $f; done",
    );
    let carol = carol.unwrap();
    assert_eq!(carol.coverage, "contested", "{carol:?}");
    assert!(credited(&f, CAROL).is_empty(), "{:?}", credited(&f, CAROL));
    let (_, bob) = f.bash_call(BOB, "bob-1", "printf b > b.txt");
    assert_eq!(bob.unwrap().coverage, "shell_observed");
    assert_eq!(credited(&f, BOB), ["b.txt"]);
}

#[test]
fn a_grok_command_that_still_runs_contests_changes_no_command_names() {
    for (wait, moved) in [(0, false), (30_000, true)] {
        let f = Fixture::new();
        for phase in ["PreToolUse", "PostToolUse"] {
            let mut event = json!({
                "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "run_terminal_command", "tool_use_id": "alice-dev",
                "tool_input": {"command": "npm run dev -- --port 4000", "block_until_ms": wait},
            });
            if phase == "PostToolUse" {
                event["isBackgrounded"] = moved.into();
            }
            let extra = ["--caller", "grok"];
            f.hook_with("claude-code", &extra, &event);
        }
        for call in ["carol-1", "carol-2"] {
            let command = format!("for f in {call}.txt*; do printf g > $f; done");
            let (_, carol) = f.bash_call(CAROL, call, &command);
            assert_eq!(
                carol.unwrap().coverage,
                "contested",
                "{call} {wait} {moved}"
            );
        }
    }
}

#[test]
fn a_grok_command_that_was_denied_contests_no_change() {
    for command in ["npm run dev -- --port 4000", "printf g > carol.txt"] {
        let f = Fixture::new();
        let grok = |phase: &str| {
            let event = json!({
                "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "run_terminal_command", "tool_use_id": "alice-dev",
                "tool_input": {"command": command, "block_until_ms": 0},
            });
            let extra = ["--caller", "grok"];
            f.hook_with("claude-code", &extra, &event)
        };
        let change = "for f in carol.txt*; do printf c > carol.txt; done";
        grok("PreToolUse");
        f.claude_bash(CAROL, "PreToolUse", "carol-1", change);
        grok("PermissionDenied");
        f.shell(change);
        let during = f.claude_bash(CAROL, "PostToolUse", "carol-1", change);
        assert_eq!(during.coverage, "shell_observed", "{command}: {during:?}");
        let (_, after) = f.bash_call(
            CAROL,
            "carol-2",
            "for f in d.txt*; do printf d > d.txt; done",
        );
        let after = after.unwrap();
        assert_eq!(after.coverage, "shell_observed", "{command}: {after:?}");
    }
}

/// A background Bash call of `command` by `session`, started and returned.
fn background(f: &Fixture, session: &str, call: &str, command: &str) {
    for phase in ["PreToolUse", "PostToolUse"] {
        f.hook(
            "claude-code",
            json!({
                "session_id": session, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "Bash", "tool_use_id": call,
                "tool_input": {"command": command, "run_in_background": true},
                "tool_response": {"stdout": "", "stderr": "", "interrupted": false,
                                  "backgroundTaskId": call},
            }),
        );
    }
}

/// `command` running as Claude Code runs a background command: a shell
/// whose arguments hold it.
fn spawn_shell(command: &str) -> Child {
    Process::new("/bin/sh")
        .args(["-c", command])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// Issue #1903: a background command kept every unnamed change from every
/// other session for two hours. Once its process is seen to have ended,
/// runs that start after that are credited again.
#[test]
fn a_background_command_seen_ended_stops_contesting_runs_that_start_after() {
    let f = Fixture::new();
    let command = format!("sleep 120; : langspan-1903-ended-{}", std::process::id());
    let mut shell = spawn_shell(&command);
    background(&f, ALICE, "alice-bg", &command);
    let unnamed = |n: u32| format!("for f in gen{n}.txt*; do printf g > $f; done");
    let (_, carol) = f.bash_call(CAROL, "carol-1", &unnamed(1));
    assert_eq!(carol.unwrap().coverage, "contested", "still running");
    shell.kill().unwrap();
    shell.wait().unwrap();
    let (_, seen) = f.bash_call(CAROL, "carol-2", &unnamed(2));
    assert_eq!(
        seen.unwrap().coverage,
        "contested",
        "it ended at some time before this run's end, maybe while it ran"
    );
    let (_, after) = f.bash_call(CAROL, "carol-3", &unnamed(3));
    assert_eq!(after.unwrap().coverage, "shell_observed", "started after");
    assert_eq!(credited(&f, CAROL), ["gen3.txt*"]);
}

/// Register `count` sessions beside `session`: more than one status view holds.
fn crowd(f: &Fixture, session: &str, count: usize) {
    use langspan::{ipc::client, protocol::Request};
    use langspan_core::{Command, LivenessStatus, Outcome, ProcessIdentity};
    let state_dir = f.base.join("state");
    let mut n = 0;
    let mut ask = |command| {
        n += 1;
        let request = Request::new(format!("crowd-{n}"), command);
        client::call(&state_dir, &request).unwrap().outcome
    };
    let Outcome::Status { state, .. } = ask(Command::Status) else {
        panic!("no status");
    };
    let beside = state.sessions().get(&format!("claude-code.{session}"));
    let workspace_id = beside.unwrap().workspace_id.clone();
    for n in 0..count {
        let session_id = format!("claude-code.crowd-{n:04}");
        ask(Command::SessionRegister {
            session_id: session_id.clone(),
            workspace_id: workspace_id.clone(),
            parent: None,
            headless: false,
        });
        let process = ProcessIdentity {
            pid: 1,
            start_token: "crowd".into(),
        };
        ask(Command::ObserveSessionLiveness {
            session_id,
            process,
            status: LivenessStatus::Alive,
        });
    }
}

/// Issue #1903: a lead's background launch of an agent lasts as long as
/// the agent, and contested every file the agent's or a parallel agent's
/// own commands wrote. A live launch with a registered session's process
/// among its descendants contests only what it names.
#[test]
fn a_background_launch_of_a_registered_agent_contests_only_what_it_names() {
    let f = Fixture::new();
    let launch = format!(
        "sleep 120 & sleep 120 # langspan-1903-launch-{}",
        std::process::id()
    );
    let mut shell = spawn_shell(&launch);
    let mut agent = 0;
    support::wait_until(
        "the launch starts its agent",
        Duration::from_secs(10),
        || {
            let out = Process::new("pgrep")
                .args(["-P", &shell.id().to_string()])
                .output()
                .unwrap();
            agent = String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .and_then(|pid| pid.trim().parse().ok())
                .unwrap_or(0);
            agent != 0
        },
    );
    background(&f, ALICE, "alice-launch", &launch);
    let unnamed = |n: u32| format!("for f in agent{n}.txt*; do printf a > $f; done");
    let run = |session: &str, call: &str, command: &str, phase: &str| {
        f.run_as(
            "work",
            &json!({
                "session_id": session, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "Bash", "tool_use_id": call,
                "tool_input": {"command": command, "description": "test command"},
            }),
            agent,
        )
    };
    f.run_as(
        "work",
        &json!({
            "session_id": BOB, "transcript_path": "/dev/null", "cwd": f.work(),
            "hook_event_name": "UserPromptSubmit", "prompt": "work",
        }),
        agent,
    );
    run(BOB, "bob-1", &unnamed(1), "PreToolUse");
    f.shell(&unnamed(1));
    let bob = run(BOB, "bob-1", &unnamed(1), "PostToolUse");
    assert_eq!(bob.coverage, "shell_observed", "{bob:?}");
    assert_eq!(credited(&f, BOB), ["agent1.txt*"]);
    // A parallel worker the launch did not start is credited too.
    let (_, carol) = f.bash_call(CAROL, "carol-1", &unnamed(2));
    assert_eq!(carol.unwrap().coverage, "shell_observed");
    assert_eq!(credited(&f, CAROL), ["agent2.txt*"]);
    crowd(&f, BOB, 400);
    let (_, carol) = f.bash_call(CAROL, "carol-crowd", &unnamed(4));
    assert_eq!(carol.unwrap().coverage, "shell_observed");
    // With its agent gone and the launch still running, the launch may
    // write anything again.
    Process::new("kill")
        .arg(agent.to_string())
        .status()
        .unwrap();
    support::wait_until("the agent exits", Duration::from_secs(10), || {
        !Process::new("kill")
            .args(["-0", &agent.to_string()])
            .status()
            .unwrap()
            .success()
    });
    let (_, after) = f.bash_call(CAROL, "carol-2", &unnamed(3));
    let _ = shell.kill();
    let _ = shell.wait();
    assert_eq!(after.unwrap().coverage, "contested");
}

/// A command that parses whole, such as a long `langspan land` or `git
/// fetch` line, writes only the files it names. While it still runs it
/// contests another session's change to one of those, and nothing else.
#[test]
fn a_running_command_that_parses_contests_only_the_files_it_names() {
    let f = Fixture::new();
    let reading = format!(
        "sleep 120; ls langspan-reads-{} 2>&1 | tail -3",
        std::process::id()
    );
    let mut shell = spawn_shell(&reading);
    assert_eq!(
        f.claude_bash(ALICE, "PreToolUse", "alice-1", &reading)
            .coverage,
        "shell_observing"
    );
    let unnamed = |n: u32| format!("for f in gen{n}.txt*; do printf g > $f; done");
    let (_, carol) = f.bash_call(CAROL, "carol-1", &unnamed(1));
    assert_eq!(carol.unwrap().coverage, "shell_observed");
    f.claude_bash(
        ALICE,
        "PreToolUse",
        "alice-2",
        "sleep 120; printf x > gen2.txt",
    );
    let (_, named) = f.bash_call(CAROL, "carol-2", "sh -c 'printf g > gen2.txt'");
    assert_eq!(
        named.unwrap().coverage,
        "contested",
        "alice-2 names gen2.txt"
    );
    assert_eq!(credited(&f, CAROL), ["gen1.txt*"]);
    shell.kill().unwrap();
    shell.wait().unwrap();
}

#[test]
fn a_first_look_too_slow_for_a_hook_is_finished_for_the_next_call() {
    let mut world = World::files("ls-slow-look", &[("a.txt", "a line\n")]).committed();
    let bin = world.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let slow = "#!/bin/sh\ncase \"$*\" in\n*status*) case \"$GIT_INDEX_FILE\" in\n\
                */git-index/*.new/index|'') [ -z \"$IN_A_HOOK\" ] || exec sleep 60; sleep 3 ;;\n\
                esac ;;\nesac\n\
                PATH=${PATH#*:}\nexec git \"$@\"\n";
    support::write_executable(bin.join("git"), slow);
    let path = support::launch_path(&bin);
    world.start(&[("PATH", path.to_str().unwrap())]);
    let (state, work) = (world.state_dir(), world.work());
    let hook = |phase: &str, call: &str, command: &str| {
        let input = json!({"command": command, "description": "test command"});
        let mut event = world.tool_event(ALICE, phase, call, "Bash", input);
        event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
        let mut hook = support::hook_command(&state, "claude-code", "work", &work, &[]);
        HookRun::of(hook.env("PATH", &path).env("IN_A_HOOK", "1"), &event)
    };
    let command = "make thing";
    let whole_time_of_a_hook = Duration::from_secs(4);
    support::wait_until(
        "a call that had time to ask",
        Duration::from_secs(30),
        || {
            let began = Instant::now();
            let first = hook("PreToolUse", "first", command);
            assert_eq!(first.coverage, "shell_unobserved", "{first:?}");
            began.elapsed() < whole_time_of_a_hook
        },
    );
    support::wait_until("the copy", Duration::from_secs(30), || {
        fs::read_dir(state.join("git-index"))
            .is_ok_and(|kept| kept.flatten().any(|kept| kept.path().is_file()))
    });
    let second = hook("PreToolUse", "second", command);
    assert_eq!(second.coverage, "shell_observing", "{second:?}");
    fs::write(work.join("a.txt"), "changed\n").unwrap();
    let after = hook("PostToolUse", "second", command);
    assert_eq!(after.coverage, "shell_observed", "{after:?}");
}

#[test]
fn a_copy_that_cannot_be_kept_is_logged_once() {
    let mut world = World::files("ls-no-copy", &[("a.txt", "a line\n")]).committed();
    let bin = world.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let tries = world.base.join("tries");
    let fails = format!(
        "#!/bin/sh\ncase \"$GIT_INDEX_FILE\" in *.new/index)\n\
         [ -n \"$IN_A_HOOK\" ] || echo try >> '{}'; exit 1 ;;\nesac\n\
         PATH=${{PATH#*:}}\nexec git \"$@\"\n",
        tries.display()
    );
    support::write_executable(bin.join("git"), fails);
    let path = support::launch_path(&bin);
    world.stop();
    let (state, log) = (world.state_dir(), world.base.join("log"));
    let env = [("PATH", path.to_str().unwrap())];
    let mut daemon = support::coordinator_not_awaited(&state, &env);
    fs::hard_link(format!("{}.stderr", state.display()), &log).unwrap();
    support::daemon_started(&state, &mut daemon);
    let tried = || {
        let tries = fs::read_to_string(&tries).unwrap_or_default();
        tries.lines().count()
    };
    let (mut calls, mut observed) = (0, false);
    support::wait_until(
        "an observed command and three tries",
        Duration::from_secs(30),
        || {
            calls += 1;
            let input = json!({"command": "make thing", "description": "test command"});
            let event =
                world.tool_event(ALICE, "PreToolUse", &format!("call-{calls}"), "Bash", input);
            let mut hook = support::hook_command(&state, "claude-code", "work", &world.work(), &[]);
            let run = HookRun::of(hook.env("PATH", &path).env("IN_A_HOOK", "1"), &event);
            observed |= run.coverage == "shell_observing";
            observed && tried() >= 3
        },
    );
    let log = || fs::read_to_string(&log).unwrap();
    support::wait_until("the log", Duration::from_secs(10), || {
        log().contains("index_copy_not_kept")
    });
    assert_eq!(log().matches("index_copy_not_kept").count(), 1, "{}", log());
}

#[test]
fn a_command_is_observed_where_git_status_prints_a_warning() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::files("ls-warned", &[("a.txt", "a line\n"), ("data/b", "b\n")]);
    let mut world = world.committed();
    world.start(&[]);
    let (work, data) = (world.work(), world.work().join("data"));
    let may = |mode| fs::set_permissions(&data, fs::Permissions::from_mode(mode)).unwrap();
    let hook = |event: &str| {
        let input = json!({"command": "make thing", "description": "test command"});
        let event = world.tool_event(ALICE, event, "call", "Bash", input);
        let state = world.state_dir();
        let mut hook = support::hook_command(&state, "claude-code", "work", &work, &[]);
        HookRun::of(&mut hook, &event)
    };
    may(0o000);
    let before = hook("PreToolUse");
    fs::write(work.join("a.txt"), "changed\n").unwrap();
    let after = hook("PostToolUse");
    may(0o755);
    assert_eq!(before.coverage, "shell_observing", "{before:?}");
    assert_eq!(after.coverage, "shell_observed", "{after:?}");
}
