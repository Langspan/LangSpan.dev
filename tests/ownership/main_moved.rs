#![cfg(unix)]
//! A session is told when `main` moves code it edited (issue #558): through
//! real hook processes, a real coordinator and a real Git repository with a
//! second worktree on `main`, since what is verified is what Git says about
//! the branches and what the line journal kept of the session's writes.

#[path = "main_moved/equivalent.rs"]
mod equivalent;
#[path = "main_moved/known.rs"]
mod known;
#[path = "main_moved/left_over.rs"]
mod left_over;
use crate::support;
use serde_json::json;
use std::{fs, path::Path};
use support::git;
use support::{HookRun, World};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const LIB: &str = "pub struct State {\n    pub a: u32,\n}\n\npub fn helper() -> u32 {\n    1\n}\n";
crate::fixture!(Fixture);

impl Fixture {
    /// `work` on branch `feat`, made from `main`, and `main-tree`, a worktree
    /// on `main` where the upstream commits are made.
    fn new() -> Self {
        let other = "pub fn other() {}\n";
        let world = Fixture(
            World::files("ls-mm", &[("src/lib.rs", LIB), ("src/other.rs", other)])
                .committed()
                .started(&[]),
        );
        let main_tree = world.base.join("main-tree");
        let main_tree = main_tree.to_str().unwrap();
        git(&world.work(), &["checkout", "--quiet", "-b", "feat"]);
        git(
            &world.work(),
            &["worktree", "add", "--quiet", main_tree, "main"],
        );
        world
    }
    /// Alice's prompt through a hook process with `BASE/bin` first on its
    /// PATH, so a test can put a `git` there. The budget is the largest the
    /// hook allows, so a loaded runner does not decide what the hook says.
    /// The text it adds to her context, or "".
    fn prompt(&self) -> String {
        self.prompt_in("work", &self.work())
    }
    fn prompt_in(&self, workspace: &str, root: &Path) -> String {
        self.told_at("UserPromptSubmit", ALICE, workspace, root)
    }
    fn told_at(&self, event: &str, session: &str, workspace: &str, root: &Path) -> String {
        let event = json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": root,
            "hook_event_name": event, "prompt": "carry on", "source": "startup",
        });
        let state = self.state_dir();
        let mut command = support::hook_command(&state, "claude-code", workspace, root, &[]);
        let (bin, path) = (self.base.join("bin"), std::env::var("PATH").unwrap());
        command.env("PATH", format!("{}:{path}", bin.display()));
        command.env("LANGSPAN_TEST_SETTLE_MS", "0");
        command.env("HOME", &self.base);
        command.env_remove("GIT_CONFIG_GLOBAL");
        command.env_remove("GIT_CONFIG_NOSYSTEM");
        HookRun::with_git_as_set(&mut command, &event).told()
    }
    /// Alice reads and writes `file` through the hooks, as Claude Code does.
    fn write(&self, file: &str, content: &str) {
        self.claude_writes(ALICE, "write-1", file, content);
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

fn short_head(root: &Path) -> String {
    git(root, &["rev-parse", "--short", "HEAD"])
        .trim()
        .to_owned()
}

#[test]
fn a_matching_remote_main_does_not_hide_a_change_on_the_remote_default() {
    let f = Fixture::new();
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
        let f = Fixture::new();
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
fn a_change_on_main_is_told_to_a_branch_of_many_other_files() {
    let f = Fixture::new();
    let root = f.work();
    for n in 0..25 {
        fs::write(root.join(format!("a{n}.txt")), "mine\n").unwrap();
    }
    fs::write(root.join("src/lib.rs"), LIB.replace("a: u32", "a: u64")).unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "--quiet", "-m", "many files"]);
    let theirs = LIB.replace("a: u32", "a: i64");
    f.on_main(&[("src/lib.rs", Some(&theirs))], "change State");
    let told = f.told();
    assert!(told.contains("`State` changed in `src/lib.rs`"), "{told}");
}

fn names_of_80_kib(folder: &Path) {
    for n in 0..400 {
        fs::write(folder.join(format!("{n:0200}.txt")), "x\n").unwrap();
    }
}

#[test]
fn a_change_is_told_however_many_files_main_changed() {
    let f = Fixture::new();
    f.write("src/lib.rs", &LIB.replace("a: u32", "a: u64"));
    f.claude_writes(
        ALICE,
        "write-2",
        "src/other.rs",
        "pub fn other() { mine() }\n",
    );
    names_of_80_kib(&f.base.join("main-tree"));
    let theirs = LIB.replace("a: u32", "a: i64");
    let main = [
        ("src/lib.rs", Some(theirs.as_str())),
        ("src/other.rs", None),
    ];
    f.on_main(&main, "change State and more");
    let told = f.told();
    assert!(told.contains("`State` changed in `src/lib.rs`"), "{told}");
    assert!(
        told.contains("`other` removed from `src/other.rs`"),
        "{told}"
    );
    assert!(told.contains("- Not compared: where code went"), "{told}");
}

#[test]
fn a_file_changed_on_both_sides_beyond_those_compared_is_counted() {
    let f = Fixture::new();
    let root = f.work();
    let main_tree = f.base.join("main-tree");
    for n in 0..25 {
        fs::write(root.join(format!("a{n}.txt")), "mine\n").unwrap();
        fs::write(main_tree.join(format!("a{n}.txt")), "theirs\n").unwrap();
    }
    fs::write(root.join("same.txt"), "same\n").unwrap();
    fs::write(main_tree.join("same.txt"), "same\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "--quiet", "-m", "many files"]);
    f.on_main(&[], "the same files");
    let told = f.told();
    assert!(
        told.contains("Not compared: 5 more file(s) that you and `main` changed"),
        "{told}"
    );
}

#[test]
fn files_of_a_branch_that_were_not_compared_are_said_once() {
    let f = Fixture::new();
    let root = f.work();
    names_of_80_kib(&root);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "--quiet", "-m", "many files"]);
    f.write("src/lib.rs", &LIB.replace("a: u32", "a: u64"));
    let theirs = LIB.replace("a: u32", "a: i64");
    f.on_main(&[("src/lib.rs", Some(&theirs))], "change State");
    let told = f.told();
    assert!(told.contains("`State` changed in `src/lib.rs`"), "{told}");
    assert!(told.contains("\n- Not compared: "), "{told}");
    assert!(!f.prompt().contains("Not compared"));
}

#[test]
fn a_session_editing_a_struct_main_moved_is_told_once_before_it_merges() {
    let f = Fixture::new();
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
    assert!(!f.prompt().contains("moved under your work"));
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
    let f = Fixture::new();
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
    support::write_executable(bin.join("git"), stall);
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
    let f = Fixture::new();
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    git(&f.work(), &["config", "user.name", "t"]);
    git(&f.work(), &["config", "user.email", "t@example.invalid"]);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state_dir())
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
        .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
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
    let f = Fixture::new();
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
    let f = Fixture::new();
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
    let f = Fixture::new();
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
