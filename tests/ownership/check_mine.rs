#![cfg(unix)]

use crate::support;

use rustix::process::{Pid, Signal, getpgid, getpgrp, kill_process, kill_process_group};
use serde_json::json;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use std::{fs, path::Path, process::Output};
use support::{
    alive, coordinator, git, hook_call, langspan_executable, private_dir, scratch_dir, wait_for,
    wait_until,
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";

fn numbered() -> String {
    (1..=20).map(|n| format!("line {n}\n")).collect()
}

fn coverage(output: &Output) -> String {
    let stderr = String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let diagnostic: serde_json::Value =
        serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    diagnostic["coverage"].as_str().unwrap().to_owned()
}

fn admit(state: &Path, work: &Path, event: serde_json::Value) -> String {
    coverage(&hook_call(
        state,
        "claude-code",
        "work",
        work,
        &["--budget-ms", "4000"],
        &event,
    ))
}

fn edit(state: &Path, work: &Path, session: &str, call: &str, file: &str, old: &str, new: &str) {
    let path = work.join(file);
    let input = json!({"file_path": path, "old_string": old, "new_string": new});
    let pre = admit(
        state,
        work,
        json!({
            "session_id": session, "cwd": work, "hook_event_name": "PreToolUse",
            "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
        }),
    );
    assert_eq!(pre, "admitted", "{call}");
    let content = fs::read_to_string(&path).unwrap();
    fs::write(&path, content.replacen(old, new, 1)).unwrap();
    let post = admit(
        state,
        work,
        json!({
            "session_id": session, "cwd": work, "hook_event_name": "PostToolUse",
            "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
            "tool_response": {"filePath": path},
        }),
    );
    assert_eq!(post, "observed", "{call}");
}

fn write_new(state: &Path, work: &Path, session: &str, call: &str, file: &str, content: &str) {
    let path = work.join(file);
    let input = json!({"file_path": path, "content": content});
    let pre = admit(
        state,
        work,
        json!({
            "session_id": session, "cwd": work, "hook_event_name": "PreToolUse",
            "tool_name": "Write", "tool_use_id": call, "tool_input": input,
        }),
    );
    assert_eq!(pre, "admitted", "{call}");
    fs::write(&path, content).unwrap();
    let post = admit(
        state,
        work,
        json!({
            "session_id": session, "cwd": work, "hook_event_name": "PostToolUse",
            "tool_name": "Write", "tool_use_id": call, "tool_input": input,
            "tool_response": {"filePath": path},
        }),
    );
    assert_eq!(post, "observed", "{call}");
}

fn session_of(id: &str) -> String {
    format!("claude-code.{id}")
}

fn check(state: &Path, work: &Path, session: &str, script: &str, target_dir: &str) -> Output {
    std::process::Command::new(langspan_executable())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("CARGO_TARGET_DIR", target_dir)
        .args(["--state-dir"])
        .arg(state)
        .args(["check", "--mine", "--session"])
        .arg(session_of(session))
        .args(["--root"])
        .arg(work)
        .args(["--", "/bin/sh", "-c", script])
        .output()
        .unwrap()
}

#[test]
fn check_mine_runs_against_only_the_callers_lines_and_leaves_the_checkout() {
    let base = scratch_dir("ls-check-mine");
    let work = base.join("work");
    let state = base.join("state");
    fs::create_dir(&work).unwrap();
    private_dir(&state);
    fs::write(work.join("shared.txt"), numbered()).unwrap();
    fs::write(work.join("b.txt"), "beta\n").unwrap();
    git(&work, &["init", "-q"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "start"]);
    let _daemon = coordinator(&state);

    edit(
        &state,
        &work,
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    edit(
        &state,
        &work,
        BOB,
        "bob-1",
        "shared.txt",
        "line 18\n",
        "line 18, by Bob\n",
    );
    write_new(
        &state,
        &work,
        BOB,
        "bob-2",
        "bob-new.txt",
        "bob half-done\n",
    );
    let before_status = git(&work, &["status", "--porcelain=v1"]);
    let before_diff = git(&work, &["diff"]);
    let before_head = git(&work, &["rev-parse", "HEAD"]);
    let before_shared = fs::read_to_string(work.join("shared.txt")).unwrap();
    let target = base.join("cargo-target");
    let script = "cat shared.txt; echo ---; if test -e bob-new.txt; then echo YES; else echo NO; fi; echo \"target:$CARGO_TARGET_DIR\"; pwd";

    let alice = check(&state, &work, ALICE, script, target.to_str().unwrap());
    let alice_out = String::from_utf8_lossy(&alice.stdout);
    assert!(
        alice.status.success(),
        "alice exit {:?}\n{alice_out}{}",
        alice.status.code(),
        String::from_utf8_lossy(&alice.stderr)
    );
    let alice_shared = numbered().replace("line 2\n", "line 2, by Alice\n");
    assert!(
        alice_out.starts_with(&alice_shared),
        "alice saw another session's lines:\n{alice_out}"
    );
    assert!(
        !alice_out.contains("by Bob"),
        "alice saw Bob's line:\n{alice_out}"
    );
    assert!(
        alice_out.contains("---\nNO\n"),
        "alice saw Bob's new file:\n{alice_out}"
    );
    assert!(
        alice_out.contains(&format!("target:{}\n", target.display())),
        "CARGO_TARGET_DIR was not passed through:\n{alice_out}"
    );
    assert_tree_removed(&alice_out);

    let bob = check(&state, &work, BOB, script, target.to_str().unwrap());
    let bob_out = String::from_utf8_lossy(&bob.stdout);
    assert!(
        bob.status.success(),
        "bob exit {:?}\n{bob_out}{}",
        bob.status.code(),
        String::from_utf8_lossy(&bob.stderr)
    );
    let bob_shared = numbered().replace("line 18\n", "line 18, by Bob\n");
    assert!(
        bob_out.starts_with(&bob_shared),
        "bob saw another session's lines:\n{bob_out}"
    );
    assert!(
        !bob_out.contains("by Alice"),
        "bob saw Alice's line:\n{bob_out}"
    );
    assert!(
        bob_out.contains("---\nYES\n"),
        "bob's new file was missing from his tree:\n{bob_out}"
    );
    assert_tree_removed(&bob_out);
    let failed = check(
        &state,
        &work,
        ALICE,
        "pwd; exit 7",
        target.to_str().unwrap(),
    );
    assert_eq!(
        failed.status.code(),
        Some(7),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );
    assert_tree_removed(&String::from_utf8_lossy(&failed.stdout));

    assert_eq!(git(&work, &["status", "--porcelain=v1"]), before_status);
    assert_eq!(git(&work, &["diff"]), before_diff);
    assert_eq!(git(&work, &["rev-parse", "HEAD"]), before_head);
    assert_eq!(
        fs::read_to_string(work.join("shared.txt")).unwrap(),
        before_shared
    );
    assert_eq!(
        fs::read_to_string(work.join("bob-new.txt")).unwrap(),
        "bob half-done\n"
    );
    assert!(!target.exists(), "the check wrote into CARGO_TARGET_DIR");
}

fn assert_tree_removed(output: &str) {
    let tree = output.lines().next_back().unwrap_or("").trim();
    assert!(
        tree.starts_with('/'),
        "the command did not print its tree:\n{output}"
    );
    assert!(
        !Path::new(tree).exists(),
        "the temporary tree was left behind: {tree}"
    );
}

#[test]
fn check_mine_removes_the_tree_and_stops_the_command_when_interrupted() {
    for (signal, code) in [(Signal::INT, 130i32), (Signal::TERM, 143)] {
        interrupt_removes_the_tree(signal, code);
    }
}

fn interrupt_removes_the_tree(signal: Signal, code: i32) {
    let base = scratch_dir("ls-check-mine-stop");
    let work = base.join("work");
    let state = base.join("state");
    fs::create_dir(&work).unwrap();
    private_dir(&state);
    fs::write(work.join("a.txt"), "a\n").unwrap();
    git(&work, &["init", "-q"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "start"]);
    let marker = base.join("marker");
    let mut run = Interrupt {
        langspan: Some(
            Command::new(langspan_executable())
                .env("LANGSPAN_AUTOSTART", "off")
                .env("LANGSPAN_CHECK_MINE_MARKER", &marker)
                .args(["--state-dir"])
                .arg(&state)
                .args(["check", "--mine", "--session", &session_of(ALICE), "--root"])
                .arg(&work)
                .args([
                    "--",
                    "/bin/sh",
                    "-c",
                    "printf '%s\\n%s\\n' \"$PWD\" \"$$\" > \"$LANGSPAN_CHECK_MINE_MARKER\"; exec sleep 120",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        ),
        group: None,
        tree: None,
    };
    let (tree, pid) = {
        let child = run.langspan.as_mut().unwrap();
        wait_for(
            "the command to start in its temporary tree",
            Duration::from_secs(30),
            || {
                if let Some(status) = child.try_wait().unwrap() {
                    return Err(format!(
                        "langspan exited before the command started: {status}"
                    ));
                }
                let text = fs::read_to_string(&marker).map_err(|error| error.to_string())?;
                let mut lines = text.lines();
                let tree = lines
                    .next()
                    .filter(|line| line.starts_with('/'))
                    .ok_or_else(|| format!("marker: {text:?}"))?
                    .to_owned();
                let pid = lines
                    .next()
                    .ok_or_else(|| format!("marker: {text:?}"))?
                    .parse::<i32>()
                    .map_err(|error| error.to_string())?;
                if !Path::new(&tree).is_dir() {
                    return Err(format!("tree is not ready: {tree}"));
                }
                if !alive(pid) {
                    return Err(format!("command {pid} is not alive"));
                }
                Ok((tree, pid))
            },
        )
    };
    let group = getpgid(Pid::from_raw(pid)).unwrap();
    assert_eq!(group, Pid::from_raw(pid).unwrap());
    assert_ne!(group, getpgrp());
    run.group = Some(group);
    run.tree = Some(Path::new(&tree).to_path_buf());
    kill_process(Pid::from_child(run.langspan.as_mut().unwrap()), signal).unwrap();
    let status = wait_for(
        "langspan to exit after the signal",
        Duration::from_secs(10),
        || {
            run.langspan
                .as_mut()
                .unwrap()
                .try_wait()
                .unwrap()
                .ok_or_else(|| "still running".to_owned())
        },
    );
    let mut stderr = String::new();
    if let Some(mut err) = run.langspan.as_mut().unwrap().stderr.take() {
        use std::io::Read;
        let _ = err.read_to_string(&mut stderr);
    }
    assert_eq!(
        status.code(),
        Some(code),
        "{signal:?} left {status:?}\n{stderr}"
    );
    assert!(
        !Path::new(&tree).exists(),
        "the temporary tree was left behind: {tree}"
    );
    wait_until(
        "the command's process group to end",
        Duration::from_secs(5),
        || {
            !alive(pid)
                && rustix::process::test_kill_process_group(group) == Err(rustix::io::Errno::SRCH)
        },
    );
    let leaked = fs::read_dir(work.join(".git"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("langspan-mine-")
        });
    assert!(!leaked, "a private index was left in .git");
    run.tree = None;
    run.group = None;
}

struct Interrupt {
    langspan: Option<Child>,
    group: Option<Pid>,
    tree: Option<std::path::PathBuf>,
}

impl Drop for Interrupt {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            let _ = kill_process_group(group, Signal::KILL);
        }
        if let Some(mut child) = self.langspan.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(tree) = self.tree.take() {
            let _ = fs::remove_dir_all(tree);
        }
    }
}

#[test]
fn check_mine_leaves_an_existing_tree_when_creation_collides() {
    let base = scratch_dir("ls-check-mine-hit");
    let work = base.join("work");
    let state = base.join("state");
    let taken = base.join("taken");
    fs::create_dir(&work).unwrap();
    private_dir(&state);
    fs::create_dir(&taken).unwrap();
    let sentinel = taken.join("sentinel");
    fs::write(&sentinel, "keep\n").unwrap();
    fs::write(work.join("a.txt"), "a\n").unwrap();
    git(&work, &["init", "-q"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "start"]);
    let output = Command::new(langspan_executable())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_CHECK_MINE_TREE", &taken)
        .args(["--state-dir"])
        .arg(&state)
        .args(["check", "--mine", "--session", &session_of(ALICE), "--root"])
        .arg(&work)
        .args(["--", "/bin/sh", "-c", "exit 0"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot create a temporary tree"),
        "{stderr}"
    );
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep\n");
}

#[test]
fn check_mine_runs_a_child_that_receives_a_literal_help_flag() {
    let base = scratch_dir("ls-check-mine-help");
    let work = base.join("work");
    let state = base.join("state");
    fs::create_dir(&work).unwrap();
    private_dir(&state);
    fs::write(work.join("a.txt"), "a\n").unwrap();
    git(&work, &["init", "-q"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "start"]);
    let output = Command::new(langspan_executable())
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["--state-dir"])
        .arg(&state)
        .args(["check", "--mine", "--session", &session_of(ALICE), "--root"])
        .arg(&work)
        .args([
            "--",
            "/bin/sh",
            "-c",
            r#"if [ "$1" = "--help" ]; then exit 7; fi; exit 2"#,
            "sh",
            "--help",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(7),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
}
