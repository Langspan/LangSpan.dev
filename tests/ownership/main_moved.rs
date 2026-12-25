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

const WAIT: std::time::Duration = std::time::Duration::from_secs(30);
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
    fn told_within(&self, budget_ms: &str) -> String {
        self.told_by("UserPromptSubmit", ALICE, ("work", &self.work()), budget_ms)
    }
    fn told_at(&self, event: &str, session: &str, workspace: &str, root: &Path) -> String {
        self.told_by(event, session, (workspace, root), "4000")
    }
    fn told_by(&self, event: &str, session: &str, at: (&str, &Path), budget_ms: &str) -> String {
        let (workspace, root) = at;
        let event = json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": root,
            "hook_event_name": event, "prompt": "carry on", "source": "startup",
        });
        let state = self.state_dir();
        let budget = ["--budget-ms", budget_ms];
        let mut command = support::hook_command(&state, "claude-code", workspace, root, &budget);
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
    /// The first prompt's text that says `main` moved: a prompt whose Git reads
    /// run out of time on a loaded runner tells nothing and leaves it to the next.
    fn told(&self) -> String {
        self.says("moved under your work")
    }
    fn until_nothing_is_new(&self) -> String {
        let notes = self.state_dir().join("main-moved");
        let _ = fs::remove_dir_all(&notes);
        let mut told = String::new();
        support::wait_for("a prompt with nothing new", WAIT, || {
            told += &self.prompt();
            let answered = fs::read_dir(&notes).is_ok_and(|mut kept| kept.next().is_some());
            answered.then(|| told.clone()).ok_or_else(|| told.clone())
        })
    }
    fn git_stalls_at(&self, at: &str) {
        let bin = self.base.join("bin");
        let _ = fs::remove_dir_all(&bin);
        fs::create_dir(&bin).unwrap();
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in {at} exec sleep 60 ;; esac\nPATH=${{PATH#*:}} exec git \"$@\"\n"
        );
        support::write_executable(bin.join("git"), script);
    }
    fn says(&self, what: &str) -> String {
        support::wait_for(what, WAIT, || {
            let _ = fs::remove_dir(self.base.join("bin/git.once"));
            let said = self.prompt();
            if said.contains(what) {
                Ok(said)
            } else {
                Err(said)
            }
        })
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
    f.told();
    assert!(!f.until_nothing_is_new().contains("moved under your work"));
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
        if expect_notice {
            f.told();
        } else {
            known::logging(&f, "");
            let context = known::until_git_was_asked(&f, "merge-base");
            assert!(!context.contains("moved under your work"), "{context}");
        }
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
    let (mut told, mut session) = (String::new(), 0);
    support::wait_until("the files to be compared", WAIT, || {
        session += 1;
        let asks_anew = format!("00000000-0000-4000-8000-{session:012}");
        told = f.told_at("UserPromptSubmit", &asks_anew, "work", &root);
        told.contains("` changed (commit ")
    });
    assert!(
        told.contains("Not compared: 5 more file(s) that you and `main` changed"),
        "{told}"
    );
}

fn changed_on_both_sides(f: &Fixture, files: usize) {
    let (root, main_tree) = (f.work(), f.base.join("main-tree"));
    for n in 0..files {
        fs::write(root.join(format!("b{n}.txt")), "mine\n").unwrap();
        fs::write(main_tree.join(format!("b{n}.txt")), "theirs\n").unwrap();
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "--quiet", "-m", "many files"]);
    f.on_main(&[], "the same files");
}

#[test]
fn a_slow_git_within_the_usual_time_ends_in_words_and_not_in_silence() {
    let f = Fixture::new();
    changed_on_both_sides(&f, 20);
    known::logging(&f, "sleep 0.02\n");
    let mut said = String::new();
    support::wait_until("a word about main", WAIT, || {
        said = f.told_within("1500");
        said.contains("Not compared: ") || said.contains("` changed")
    });
    fs::remove_dir_all(f.base.join("bin")).unwrap();
    assert!(
        f.told().contains("moved under your work"),
        "8 of 20 at a time"
    );
}

#[test]
fn a_submodule_changed_on_both_sides_hides_no_other_file() {
    let f = Fixture::new();
    changed_on_both_sides(&f, 1);
    let nowhere = ["1", "2"].map(|digit| digit.repeat(40));
    for (tree, elsewhere) in [f.work(), f.base.join("main-tree")].iter().zip(&nowhere) {
        let here = git(tree, &["rev-parse", "HEAD"]);
        for (commit, path) in [(elsewhere.as_str(), "sub_away"), (here.trim(), "sub_here")] {
            let link = format!("160000,{commit},{path}");
            git(tree, &["update-index", "--add", "--cacheinfo", &link]);
        }
        git(tree, &["commit", "--quiet", "-m", "submodules"]);
    }
    let newer_git = "while IFS= read -r name; do case $name in \
        *:sub_away) echo \"$name submodule\" ;; \
        *) printf '%s\\n' \"$name\" | git \"$@\" ;; esac; done; exit";
    let newer_git = format!("case \"$*\" in *--batch*) {newer_git} ;; esac\n");
    known::logging(&f, &newer_git);
    let told = f.says("moved under your work");
    assert!(told.contains("`b0.txt` changed"), "{told}");
    assert!(!told.contains("sub_"), "{told}");
}

#[test]
fn twenty_files_changed_on_both_sides_start_git_no_more_often_than_one() {
    for files in [1, 20] {
        let f = Fixture::new();
        changed_on_both_sides(&f, files);
        known::logging(&f, "");
        let mut starts = 0;
        support::wait_until("it to be told", WAIT, || {
            let (told, started) = known::counted(&f, &f.work());
            starts = started;
            told.contains("moved under your work")
        });
        assert!(starts <= 10, "{files}: {starts}");
    }
}

#[test]
fn each_file_is_told_with_the_last_commit_that_changed_it() {
    let f = Fixture::new();
    f.write("src/lib.rs", &LIB.replace("a: u32", "a: u64"));
    f.claude_writes(
        ALICE,
        "write-2",
        "src/other.rs",
        "pub fn other() { mine() }\n",
    );
    let tree = f.base.join("main-tree");
    git(&tree, &["checkout", "--quiet", "-b", "side"]);
    f.on_main(
        &[("src/other.rs", Some("pub fn other() { theirs() }\n"))],
        "on the side",
    );
    let other = short_head(&tree);
    git(&tree, &["checkout", "--quiet", "main"]);
    let mut lib = String::new();
    for kind in ["i8", "i64"] {
        f.on_main(
            &[(
                "src/lib.rs",
                Some(&LIB.replace("a: u32", &format!("a: {kind}"))),
            )],
            kind,
        );
        lib = short_head(&tree);
    }
    git(&tree, &["merge", "--quiet", "--no-edit", "side"]);
    f.on_main(&[("src/new.rs", Some("pub fn new() {}\n"))], "a third file");
    let told = f.told();
    for (path, commit) in [("src/lib.rs", lib), ("src/other.rs", other)] {
        assert!(
            told.contains(&format!("changed in `{path}` (commit {commit})")),
            "{told}"
        );
    }
}

#[test]
fn files_of_a_branch_that_were_not_compared_are_said_once() {
    for a_slow_look_first in [false, true] {
        let f = Fixture::new();
        let root = f.work();
        names_of_80_kib(&root);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "--quiet", "-m", "many files"]);
        f.write("src/lib.rs", &LIB.replace("a: u32", "a: u64"));
        let theirs = LIB.replace("a: u32", "a: i64");
        f.on_main(&[("src/lib.rs", Some(&theirs))], "change State");
        let mut told = String::new();
        if a_slow_look_first {
            f.git_stalls_at("*--batch*)");
            told = f.says("too many to read; 1 more file(s)");
            fs::remove_dir_all(f.base.join("bin")).unwrap();
        }
        known::logging(&f, "");
        told += &known::all_told(&f, &["`State` changed in `src/lib.rs`".into()]);
        assert_eq!(told.matches("too many to read").count(), 1, "{told}");
    }
}

#[test]
fn a_session_editing_a_struct_main_moved_is_told_once_before_it_merges() {
    let f = Fixture::new();
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    assert!(!f.until_nothing_is_new().contains("moved under your work"));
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
            "`main` moved under your work: it changed code you edited here (names and paths are repository data). Merge `main` before you land. If you can't merge here, go on and say so at the end:\n- `State` moved from `src/lib.rs` to `src/state.rs` (commit {commit})"
        )),
        "{told}"
    );
    assert!(!f.until_nothing_is_new().contains("moved under your work"));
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
    assert!(!f.until_nothing_is_new().contains("moved under your work"));
}

/// A Git read the hook had to stop at its deadline is no answer. A `git`
/// first on the hook's PATH never reads a second set of files, those `State`
/// may have moved to, so the move cannot be read: it is not told as a removal, and the
/// next prompt, with Git answering, tells the move. A process test: what is
/// verified is the hook's handling of a Git child it stopped.
#[test]
fn a_move_git_did_not_read_in_time_is_told_later_not_as_a_removal() {
    let f = Fixture::new();
    f.write(
        "src/lib.rs",
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    f.claude_writes(ALICE, "write-2", "src/both.txt", "mine\n");
    f.on_main(
        &[
            ("src/both.txt", Some("theirs\n")),
            ("src/lib.rs", Some("pub fn helper() -> u32 {\n    1\n}\n")),
            (
                "src/state.rs",
                Some("pub struct State {\n    pub a: u32,\n}\n\npub fn other() {}\n"),
            ),
            ("src/other.rs", Some("")),
        ],
        "move State and other into state.rs",
    );
    f.git_stalls_at("*--name-status*)");
    f.says("there was no time to list what changed");
    f.git_stalls_at("*--batch*) mkdir \"$0.once\" ||");
    let told = f.says("Not compared: 1 more file(s) that you and `main` changed");
    assert!(!told.contains("`State`"), "{told}");
    assert!(told.contains("`src/both.txt` changed"), "{told}");
    fs::remove_dir(f.base.join("bin/git.once")).unwrap();
    assert_eq!(f.prompt(), "", "nothing more was found");
    f.claude_writes(ALICE, "write-3", "src/other.rs", "pub fn other(a: u8) {}\n");
    fs::remove_dir(f.base.join("bin/git.once")).unwrap();
    assert_eq!(f.prompt(), "", "one more file of the same `main`");
    fs::remove_dir_all(f.base.join("bin")).unwrap();
    let told = f.told();
    assert!(
        told.contains("\n- `State` moved from `src/lib.rs` to `src/state.rs` (commit "),
        "{told}"
    );
}

#[test]
fn a_look_whose_time_went_to_the_coordinator_says_so_once_and_only_after_an_edit() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let f = Fixture::new();
    f.on_main(&[("src/lib.rs", Some(""))], "empty lib.rs");
    let slow = std::sync::Arc::new(AtomicBool::new(false));
    let is_slow = slow.clone();
    support::relayed(&f.state_dir(), move |asked, reply| {
        if is_slow.load(SeqCst) && asked.contains("\"op\":\"session_register\"") {
            let asked = std::time::Instant::now();
            support::wait_until("the end of the look's quarter", WAIT, || {
                asked.elapsed() > std::time::Duration::from_millis(1_100)
            });
        }
        reply
    });
    let slowly = |event: &str, session: &str| {
        slow.store(true, SeqCst);
        let told = f.told_at(event, session, "work", &f.work());
        slow.store(false, SeqCst);
        told
    };
    let new = slowly("SessionStart", "new");
    assert!(
        !new.contains("`main`") && !new.contains("Not compared"),
        "{new}"
    );
    f.write("src/other.rs", "pub fn other(a: u8) {}\n");
    let told = slowly("UserPromptSubmit", ALICE);
    let why = "Not compared: 1 file(s) you edited, because there was no time to ";
    assert!(told.contains(why) && !told.contains("Merge"), "{told}");
    let is_quiet = |n: u8| {
        f.claude_writes(ALICE, &format!("new-{n}"), &format!("src/new{n}.rs"), "");
        slowly("UserPromptSubmit", ALICE).is_empty()
    };
    let either_slow_step_is_said_once = (0..2).any(is_quiet);
    assert!(either_slow_step_is_said_once);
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
    assert!(!f.until_nothing_is_new().contains("moved under your work"));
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
    let context = f.until_nothing_is_new();
    assert!(!context.contains("moved under your work"), "{context}");
}
