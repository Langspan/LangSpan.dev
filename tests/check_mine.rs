#![cfg(unix)]

mod support;

use serde_json::json;
use std::{fs, path::Path, process::Output};
use support::{coordinator, git, hook_call, langspan_executable, private_dir, scratch_dir};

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
    let script = "cat shared.txt; echo ---; if test -e bob-new.txt; then echo YES; else echo NO; fi; echo \"target:$CARGO_TARGET_DIR\"";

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
    let failed = check(&state, &work, ALICE, "exit 7", target.to_str().unwrap());
    assert_eq!(
        failed.status.code(),
        Some(7),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );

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
