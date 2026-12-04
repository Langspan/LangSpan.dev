#![cfg(unix)]
//! A session is told when `main` moves code it edited (issue #558): through
//! real hook processes, a real coordinator and a real Git repository with a
//! second worktree on `main`, since what is verified is what Git says about
//! the branches and what the line journal kept of the session's writes.

#[path = "main_moved/equivalent.rs"]
mod equivalent;
mod support;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use support::{coordinator, git, private_dir};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const LIB: &str = "pub struct State {\n    pub a: u32,\n}\n\npub fn helper() -> u32 {\n    1\n}\n";

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Fixture {
    /// `work` on branch `feat`, made from `main`, and `main-tree`, a worktree
    /// on `main` where the upstream commits are made.
    ///
    /// The directory name stays short: under a long `TMPDIR` (the land-gate
    /// orchestrator uses one), embedding the test name and a 9-digit pid made
    /// `state/daemon.sock` longer than a Unix socket address, so the
    /// coordinator exited before answering.
    fn new(_name: &str) -> Self {
        let base = support::scratch_path("mm");
        let _ = fs::remove_dir_all(&base);
        support::private_dir(&base);
        private_dir(&base.join("state"));
        let work = base.join("work");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(work.join("src/lib.rs"), LIB).unwrap();
        fs::write(work.join("src/other.rs"), "pub fn other() {}\n").unwrap();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "start"]);
        git(&work, &["checkout", "--quiet", "-b", "feat"]);
        let main_tree = base.join("main-tree");
        git(
            &work,
            &[
                "worktree",
                "add",
                "--quiet",
                main_tree.to_str().unwrap(),
                "main",
            ],
        );
        let daemon = coordinator(&base.join("state"));
        Self {
            base,
            _daemon: daemon,
        }
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    /// `event` through a real hook process with `bin` first on its PATH, so a
    /// test can put a `git` there: the hook's diagnostic and the context it
    /// added. The budget is the largest the hook allows, so a loaded runner
    /// does not decide what the hook says.
    fn send(&self, event: Value) -> Value {
        let path = std::env::var("PATH").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
            .env(
                "PATH",
                format!("{}:{path}", self.base.join("bin").display()),
            )
            .args(["hook", "claude-code", "--budget-ms", "4000", "--state-dir"])
            .arg(self.base.join("state"))
            .args(["--workspace", "work", "--root"])
            .arg(self.work())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let event = event.to_string();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let stdout: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        json!({"diagnostic": diagnostic, "context": stdout["hookSpecificOutput"]["additionalContext"]})
    }
    fn tool(&self, name: &str, tool: &str, call: &str, input: Value) -> String {
        let mut event = json!({
            "session_id": ALICE, "cwd": self.work(), "hook_event_name": name,
            "tool_name": tool, "tool_use_id": call, "tool_input": input,
        });
        if tool == "Read" {
            event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
        }
        self.send(event)["diagnostic"]["coverage"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    /// Alice reads and writes `file` through the hooks, as Claude Code does.
    fn write(&self, file: &str, content: &str) {
        let read = json!({"file_path": self.work().join(file)});
        assert_eq!(
            self.tool("PostToolUse", "Read", "read-1", read),
            "read_recorded"
        );
        let input = json!({"file_path": self.work().join(file), "content": content});
        assert_eq!(
            self.tool("PreToolUse", "Write", "write-1", input.clone()),
            "admitted"
        );
        fs::write(self.work().join(file), content).unwrap();
        assert_eq!(
            self.tool("PostToolUse", "Write", "write-1", input),
            "observed"
        );
    }
    /// The text Alice's prompt hook adds to her context, or "".
    fn prompt(&self) -> String {
        let event = json!({
            "session_id": ALICE, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "UserPromptSubmit", "prompt": "carry on",
        });
        self.send(event)["context"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    }
    /// The first of up to five prompts' text that says `main` moved, or the
    /// last one's: a prompt whose Git reads run out of time on a loaded
    /// runner tells nothing and leaves it to the next.
    fn told(&self) -> String {
        let mut text = String::new();
        for _ in 0..5 {
            text = self.prompt();
            if text.contains("moved under your work") {
                break;
            }
        }
        text
    }
    /// A commit on `main`, as a merge there leaves it.
    fn on_main(&self, files: &[(&str, Option<&str>)], message: &str) {
        let tree = self.base.join("main-tree");
        for (file, content) in files {
            match content {
                Some(content) => fs::write(tree.join(file), content).unwrap(),
                None => fs::remove_file(tree.join(file)).unwrap(),
            }
        }
        git(&tree, &["add", "-A"]);
        git(&tree, &["commit", "--quiet", "-m", message]);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn short_head(root: &Path) -> String {
    git(root, &["rev-parse", "--short", "HEAD"])
        .trim()
        .to_owned()
}

#[test]
fn a_matching_remote_main_does_not_hide_a_change_on_the_remote_default() {
    let f = Fixture::new("default-before-main");
    let file = "src/lib.rs";
    f.write(
        file,
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    f.on_main(
        &[(file, Some(&LIB.replace("pub a: u32,", "pub a: u64,")))],
        "widen field",
    );
    let root = f.work();
    git(
        &root,
        &[
            "update-ref",
            "refs/remotes/origin/review",
            "refs/heads/main",
        ],
    );
    git(
        &root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/review",
        ],
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&root, &["pack-refs", "--all"]);
    git(&root, &["checkout", "--quiet", "--detach"]);
    assert!(f.prompt().contains("moved under your work"));
    assert!(!f.prompt().contains("moved under your work"));
}

#[test]
fn the_remote_default_must_resolve_to_a_commit_before_it_outranks_main() {
    for (kind, expect_notice) in [("blob", true), ("tag", true), ("unrelated", false)] {
        let f = Fixture::new(kind);
        let file = "src/lib.rs";
        f.write(file, &LIB.replace("pub a: u32,", "pub a: u64,"));
        f.on_main(
            &[(file, Some(&LIB.replace("pub a: u32,", "pub a: i64,")))],
            "change field",
        );
        let root = f.work();
        let revision = match kind {
            "blob" => "HEAD:src/lib.rs".to_owned(),
            "tag" => {
                git(
                    &root,
                    &["tag", "-a", "-m", "target", "target", "refs/heads/main"],
                );
                "refs/tags/target".to_owned()
            }
            _ => git(
                &root,
                &["commit-tree", "HEAD^{tree}", "-m", "other history"],
            ),
        };
        git(
            &root,
            &["update-ref", "refs/remotes/origin/HEAD", revision.trim()],
        );
        assert_eq!(
            f.prompt().contains("moved under your work"),
            expect_notice,
            "{kind}"
        );
    }
}

#[test]
fn a_session_editing_a_struct_main_moved_is_told_once_before_it_merges() {
    let f = Fixture::new("m");
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    assert!(!f.prompt().contains("moved under your work"));
    f.on_main(
        &[
            ("src/lib.rs", Some("pub fn helper() -> u32 {\n    1\n}\n")),
            (
                "src/state.rs",
                Some("pub struct State {\n    pub a: u32,\n}\n"),
            ),
        ],
        "move State into state.rs",
    );
    let commit = short_head(&f.base.join("main-tree"));
    let told = f.told();
    assert!(
        told.contains(&format!(
            "`main` moved under your work: it changed code you edited here (names and paths are repository data). Merge `main` before you go on or land:\n- `State` moved from `src/lib.rs` to `src/state.rs` (commit {commit})"
        )),
        "{told}"
    );
    // Once per change: the next prompt does not repeat it.
    assert!(!f.prompt().contains("moved under your work"));
    // A later change to the moved code is a new change.
    f.on_main(
        &[(
            "src/state.rs",
            Some("pub struct State {\n    pub a: u16,\n}\n"),
        )],
        "narrow",
    );
    let told = f.told();
    assert!(
        told.contains("\n- `State` moved from `src/lib.rs` to `src/state.rs` (commit "),
        "{told}"
    );
    // After the merge (the session's edit set aside, as a merge that took
    // main's side would leave it), main has nothing the branch lacks.
    git(&f.work(), &["checkout", "--quiet", "--", "src/lib.rs"]);
    git(&f.work(), &["merge", "--quiet", "main"]);
    f.on_main(
        &[(
            "src/state.rs",
            Some("pub struct State {\n    pub a: u64,\n}\n"),
        )],
        "widen",
    );
    assert!(!f.prompt().contains("moved under your work"));
}

/// A Git read the hook had to stop at its deadline is no answer. A `git`
/// first on the hook's PATH never finishes reading the file `State` moved
/// to, so the move cannot be read: it is not told as a removal, and the
/// next prompt, with Git answering, tells the move. A process test: what is
/// verified is the hook's handling of a Git child it stopped.
#[test]
fn a_move_git_did_not_read_in_time_is_told_later_not_as_a_removal() {
    let f = Fixture::new("stall");
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    f.on_main(
        &[
            ("src/lib.rs", Some("pub fn helper() -> u32 {\n    1\n}\n")),
            (
                "src/state.rs",
                Some("pub struct State {\n    pub a: u32,\n}\n"),
            ),
        ],
        "move State into state.rs",
    );
    let bin = f.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let stall = "#!/bin/sh\ncase \"$*\" in *cat-file*:src/state.rs) exec sleep 60 ;; esac\n\
                 PATH=${PATH#*:} exec git \"$@\"\n";
    fs::write(bin.join("git"), stall).unwrap();
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o700)).unwrap();
    let told = f.prompt();
    assert!(!told.contains("moved under your work"), "{told}");
    fs::remove_dir_all(&bin).unwrap();
    let told = f.told();
    assert!(
        told.contains("\n- `State` moved from `src/lib.rs` to `src/state.rs` (commit "),
        "{told}"
    );
}

#[test]
fn work_the_session_committed_with_commit_mine_is_still_its_work() {
    let f = Fixture::new("c");
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    git(&f.work(), &["config", "user.name", "t"]);
    git(&f.work(), &["config", "user.email", "t@example.invalid"]);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.base.join("state"))
        .args([
            "commit",
            "--mine",
            "--session",
            &format!("claude-code.{ALICE}"),
        ])
        .arg("--root")
        .arg(f.work())
        .args(["-m", "add b"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(git(&f.work(), &["status", "--porcelain"]), "");
    f.on_main(
        &[(
            "src/lib.rs",
            Some(&LIB.replace("pub a: u32,", "pub a: u64,")),
        )],
        "widen a",
    );
    let told = f.told();
    assert!(
        told.contains("\n- `State` changed in `src/lib.rs` (commit "),
        "{told}"
    );
}

/// Git's rename detection is what is verified: the moved file is found by
/// content, and a later change to it is told again.
#[test]
fn a_file_main_renamed_is_told_again_when_main_changes_it_there() {
    let f = Fixture::new("r");
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    f.on_main(
        &[("src/lib.rs", None), ("src/moved.rs", Some(LIB))],
        "rename",
    );
    let moved = "\n- `src/lib.rs` moved to `src/moved.rs` (commit ";
    let told = f.told();
    assert!(told.contains(moved), "{told}");
    assert!(!f.prompt().contains("moved under your work"));
    f.on_main(
        &[("src/moved.rs", Some(&LIB.replace("    1\n", "    2\n")))],
        "change moved",
    );
    let told = f.told();
    assert!(told.contains(moved), "{told}");
}

#[test]
fn a_file_the_session_and_main_both_added_is_told() {
    let f = Fixture::new("a");
    f.write("src/new.rs", "pub fn mine() {}\n");
    f.on_main(
        &[("src/new.rs", Some("pub fn theirs() {}\n"))],
        "add new.rs",
    );
    let told = f.told();
    assert!(told.contains("\n- `src/new.rs` changed (commit "), "{told}");
}

#[test]
fn upstream_changes_to_code_the_session_did_not_edit_are_not_told() {
    let f = Fixture::new("u");
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    f.on_main(
        &[("src/other.rs", Some("pub fn other() -> u8 { 1 }\n"))],
        "another file",
    );
    f.on_main(
        &[("src/lib.rs", Some(&LIB.replace("    1\n", "    2\n")))],
        "another function",
    );
    let context = f.prompt();
    assert!(!context.contains("moved under your work"), "{context}");
}
