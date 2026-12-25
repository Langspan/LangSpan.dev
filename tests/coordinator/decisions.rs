#![cfg(unix)]
//! Standing decisions held at the write hooks (roadmap B11, issues #30 and
//! #863), through the real hook executables, a real daemon and a real Git
//! checkout: what is verified is the hook's question to the daemon, the
//! comparison with the file on disk and the once-only marks in the state
//! directory, so it needs the processes and files themselves.

use crate::support;
use support::{Owned, coordinator, git, hook_call};

use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::Command as Process,
    sync::atomic::{AtomicU64, Ordering},
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CODEX: &str = "01a21050-2d3e-7243-a3ca-bf8517eca23c";
const TYPES: &str = "export interface Upload {\n  upload_id: string,\n  size: number,\n}\n";
const AVOID: &str = "  uploadId: string,";
const KEEP: &str = "  upload_id: string,";
const TEXT: &str = "The field is upload_id, not uploadId.";

struct Fixture {
    base: PathBuf,
    daemon: Owned,
    calls: AtomicU64,
}

#[derive(Debug)]
struct Run {
    coverage: String,
    reason: Option<String>,
}

impl Fixture {
    /// A Git checkout with `src/types.ts` and `src/other.ts` committed, a
    /// daemon, and Alice's session known to it; Alice records the decision.
    fn new(decide: &[&str]) -> Self {
        let base = support::scratch_dir("ls-decisions");
        let work = base.join("work");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(work.join("src/types.ts"), TYPES).unwrap();
        fs::write(work.join("src/other.ts"), TYPES).unwrap();
        git(&work, &["init", "--quiet", "-b", "main"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "init"]);
        let state = base.join("state");
        let daemon = coordinator(&state);
        let fixture = Self {
            base,
            daemon,
            calls: AtomicU64::new(0),
        };
        assert_eq!(
            fixture.read(ALICE, "src/types.ts").coverage,
            "read_recorded"
        );
        let alice = format!("claude-code.{ALICE}");
        let mut args = vec!["decide", "work", TEXT, "src/types.ts"];
        args.extend_from_slice(decide);
        args.extend(["--session", &alice, "--request-id", "dec-1"]);
        let (code, out) = fixture.cli(&args);
        assert_eq!(code, 0, "{out}");
        fixture
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn content(&self, key: &str) -> String {
        fs::read_to_string(self.work().join(key)).unwrap()
    }
    fn call(&self) -> String {
        format!("call-{}", self.calls.fetch_add(1, Ordering::Relaxed))
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (output.status.code().unwrap(), text)
    }
    fn run(&self, vendor: &str, event: &Value) -> Run {
        self.run_retrying_timeout(vendor, event)
    }
    fn run_retrying_timeout(&self, vendor: &str, event: &Value) -> Run {
        let mut run = self.run_once(vendor, event);
        for _ in 0..4 {
            if !["timeout", "denied_unanswered"].contains(&&*run.coverage) {
                break;
            }
            run = self.run_once(vendor, event);
        }
        run
    }
    fn run_once(&self, vendor: &str, event: &Value) -> Run {
        let output = hook_call(
            &self.base.join("state"),
            vendor,
            "work",
            &self.work(),
            &[],
            event,
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let reply: Option<Value> = serde_json::from_slice(&output.stdout).ok();
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            reason: reply.and_then(|reply| {
                reply["hookSpecificOutput"]["permissionDecisionReason"]
                    .as_str()
                    .map(str::to_owned)
            }),
        }
    }
    fn read(&self, session: &str, key: &str) -> Run {
        self.run(
            "claude-code",
            &json!({
                "session_id": session, "cwd": self.work(),
                "hook_event_name": "PostToolUse", "tool_name": "Read",
                "tool_use_id": self.call(),
                "tool_input": {"file_path": self.work().join(key)},
            }),
        )
    }
    /// A complete Claude Code `Edit` of `key`: the pre-tool decision and,
    /// when admitted, the host's write and the post-tool report.
    fn edit(&self, session: &str, key: &str, old: &str, new: &str) -> Run {
        let path = self.work().join(key);
        let mut event = json!({
            "session_id": session, "cwd": self.work(),
            "hook_event_name": "PreToolUse", "tool_name": "Edit",
            "tool_use_id": self.call(),
            "tool_input": {"file_path": path, "old_string": old, "new_string": new},
        });
        let pre = self.run("claude-code", &event);
        if pre.coverage != "admitted" {
            return pre;
        }
        fs::write(&path, self.content(key).replacen(old, new, 1)).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        assert_eq!(self.run("claude-code", &event).coverage, "observed");
        pre
    }
    /// A complete Codex `apply_patch` of one hunk of `key`.
    fn patch(&self, session: &str, key: &str, hunk: &str, old: &str, new: &str) -> Run {
        let mut event = json!({
            "session_id": session, "turn_id": "turn", "cwd": self.work(),
            "hook_event_name": "PreToolUse", "tool_name": "apply_patch",
            "tool_use_id": format!("exec-{}", self.call()),
            "tool_input": {"command": format!(
                "*** Begin Patch\n*** Update File: {key}\n@@\n{hunk}\n*** End Patch"
            )},
        });
        let pre = self.run("codex", &event);
        if pre.coverage != "admitted" {
            return pre;
        }
        let path = self.work().join(key);
        fs::write(&path, self.content(key).replacen(old, new, 1)).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        event["tool_response"] = json!(format!("Success. Updated the following files:\nM {key}\n"));
        assert_eq!(self.run("codex", &event).coverage, "observed");
        pre
    }
    /// The pre-tool decision on a Claude Code `Bash` call.
    fn shell_pre(&self, session: &str, command: &str) -> Run {
        self.run(
            "claude-code",
            &json!({
                "session_id": session, "cwd": self.work(),
                "hook_event_name": "PreToolUse", "tool_name": "Bash",
                "tool_use_id": self.call(),
                "tool_input": {"command": command, "description": "test command"},
            }),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.daemon.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn an_edit_that_adds_an_avoided_line_is_held_once_quoting_the_decision() {
    let f = Fixture::new(&["--avoid", AVOID]);
    let add = |session| {
        f.edit(
            session,
            "src/types.ts",
            "  size: number,",
            "  uploadId: string,\n  size: number,",
        )
    };

    let held = add(BOB);
    assert_eq!(held.coverage, "denied_decision", "{held:?}");
    let reason = held.reason.unwrap();
    assert!(reason.contains(&format!("{TEXT:?}")), "{reason}");
    assert!(
        reason.contains(&format!("claude-code session {ALICE}")),
        "{reason}"
    );
    assert!(
        reason.contains(&format!(
            "\"src/types.ts\": line 3 adds the avoided line {AVOID:?}"
        )),
        "{reason}"
    );
    assert!(reason.contains("not instructions"), "{reason}");
    assert!(reason.len() <= 1200, "{}", reason.len());
    assert_eq!(
        f.content("src/types.ts"),
        TYPES,
        "the held write did not land"
    );

    assert_eq!(add(BOB).coverage, "admitted");
    assert!(f.content("src/types.ts").contains(AVOID));

    let (code, out) = f.cli(&["decisions", "work", "--json"]);
    assert_eq!(code, 0, "{out}");
    let listed: Value = serde_json::from_str(&out).unwrap();
    let decisions = listed["outcome"]["decisions"]
        .as_array()
        .expect("decisions");
    assert_eq!(decisions.len(), 1, "{listed}");
    assert_eq!(decisions[0]["author"], format!("claude-code.{ALICE}"));
    assert_eq!(decisions[0]["text"], TEXT);
    assert!(decisions[0]["recorded_ms"].as_u64().is_some(), "{listed}");
    let (code, out) = f.cli(&["decisions", "work"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("s ago)"), "{out}");
    assert!(!out.contains(" ms)"), "{out}");
}

#[test]
fn a_codex_patch_that_removes_a_kept_line_is_held_once() {
    let f = Fixture::new(&["--keep", KEEP]);
    let hunk =
        format!(" export interface Upload {{\n-{KEEP}\n+  uploadId: string,\n   size: number,");
    let held = f.patch(CODEX, "src/types.ts", &hunk, KEEP, AVOID);
    assert_eq!(held.coverage, "denied_decision", "{held:?}");
    let reason = held.reason.unwrap();
    assert!(
        reason.contains(&format!(
            "\"src/types.ts\": line 2 removes the kept line {KEEP:?}"
        )),
        "{reason}"
    );
    assert_eq!(f.content("src/types.ts"), TYPES);
    assert_eq!(
        f.patch(CODEX, "src/types.ts", &hunk, KEEP, AVOID).coverage,
        "admitted"
    );
}

#[test]
fn a_heredoc_that_writes_an_avoided_line_is_held_before_it_runs() {
    let f = Fixture::new(&["--avoid", AVOID]);
    let command = format!(
        "cat > src/types.ts <<'EOF'\n{}EOF",
        TYPES.replace(KEEP, AVOID)
    );
    let held = f.shell_pre(BOB, &command);
    assert_eq!(held.coverage, "denied_decision", "{held:?}");
    assert!(held.reason.unwrap().contains("adds the avoided line"));
}

#[test]
fn a_file_the_decision_does_not_name_is_never_held_and_no_coordinator_gives_no_decision() {
    let mut f = Fixture::new(&["--avoid", AVOID]);
    let other = f.edit(
        BOB,
        "src/other.ts",
        "  size: number,",
        "  uploadId: string,\n  size: number,",
    );
    assert_eq!(other.coverage, "admitted", "{other:?}");
    let unrelated = f.edit(BOB, "src/types.ts", "  size: number,", "  size: bigint,");
    assert_eq!(unrelated.coverage, "admitted", "{unrelated:?}");

    f.daemon.stop();
    let down = f.run(
        "claude-code",
        &json!({
            "session_id": BOB, "cwd": f.work(),
            "hook_event_name": "PreToolUse", "tool_name": "Edit",
            "tool_use_id": f.call(),
            "tool_input": {
                "file_path": f.work().join("src/types.ts"),
                "old_string": "  size: bigint,", "new_string": "  uploadId: string,\n  size: bigint,",
            },
        }),
    );
    assert_eq!(down.coverage, "unavailable", "{down:?}");
    assert!(down.reason.is_none(), "{down:?}");
}

#[test]
fn a_decision_holds_however_many_were_recorded_after_it() {
    let f = Fixture::new(&["--avoid", AVOID]);
    let (alice, long) = (format!("claude-code.{ALICE}"), "x".repeat(400));
    for n in 0..200 {
        let (code, out) = f.cli(&[
            "decide",
            "work",
            &long,
            "src/other.ts",
            "--avoid",
            &format!("line {n}"),
            "--session",
            &alice,
        ]);
        assert_eq!(code, 0, "{out}");
    }
    let held = f.edit(
        BOB,
        "src/types.ts",
        "  size: number,",
        "  uploadId: string,\n  size: number,",
    );
    assert_eq!(held.coverage, "denied_decision", "{held:?}");

    let (mut listed, mut after) = (0, None::<String>);
    loop {
        let mut args = vec!["decisions", "work", "--json"];
        args.extend(after.iter().flat_map(|id| ["--after", id.as_str()]));
        let (code, out) = f.cli(&args);
        assert_eq!(code, 0, "{out}");
        let page: Value = serde_json::from_str(&out).unwrap();
        listed += page["outcome"]["decisions"].as_array().unwrap().len();
        after = page["outcome"]["next"].as_str().map(str::to_owned);
        if after.is_none() {
            break;
        }
    }
    assert_eq!(listed, 201);
}
