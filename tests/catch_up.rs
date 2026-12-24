#![cfg(unix)]
//! `langspan catch-up` (issue #728): a shared checkout brought up to date
//! with its integration branch file by file, never by a whole-tree reset.
//! These run the real binary against real Git repositories with a bare
//! remote, because what they verify is Git's behavior: the in-memory merge,
//! the three-way merge into a working copy, the index and the branch move.
//! The last one adds a real coordinator and the real hook, because what it
//! verifies is that the session whose edit was merged into hears of it.

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";

mod support;

fn git_out(root: &Path, args: &[&str]) -> String {
    support::git(root, args).trim().to_owned()
}

const B: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

/// A bare remote with `trunk`, the shared checkout `work` on it, and
/// `other`, a clone that pushes the integration branch's new commits.
struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new() -> Self {
        let base = support::scratch_dir("ls-catch-up");
        let hub = base.join("hub.git");
        let hub = hub.to_str().unwrap();
        git_out(
            &base,
            &["init", "-q", "--bare", "--initial-branch=trunk", hub],
        );
        git_out(&base, &["clone", "-q", hub, "work"]);
        let world = Self { base };
        let work = world.work();
        git_out(&work, &["checkout", "-q", "-b", "trunk"]);
        for (file, text) in [("a.txt", "a\n"), ("b.txt", B), ("c.txt", "c\n")] {
            fs::write(work.join(file), text).unwrap();
        }
        git_out(&work, &["add", "."]);
        git_out(&work, &["commit", "-q", "-m", "base"]);
        git_out(&work, &["push", "-q", "origin", "trunk"]);
        git_out(&world.base, &["clone", "-q", hub, "other"]);
        world
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.work().join(file)).unwrap()
    }
    /// A commit on the remote's trunk, made in `other`: `files` written
    /// (`None` deletes one).
    fn upstream(&self, files: &[(&str, Option<&str>)]) -> String {
        let other = self.base.join("other");
        git_out(&other, &["pull", "-q", "--ff-only"]);
        for (file, text) in files {
            match text {
                Some(text) => {
                    fs::create_dir_all(other.join(file).parent().unwrap()).unwrap();
                    fs::write(other.join(file), text).unwrap();
                }
                None => fs::remove_file(other.join(file)).unwrap(),
            }
        }
        git_out(&other, &["add", "-A"]);
        git_out(&other, &["commit", "-q", "-m", "upstream"]);
        git_out(&other, &["push", "-q", "origin", "trunk"]);
        git_out(&other, &["rev-parse", "HEAD"])
    }
    /// `langspan catch-up --json` in `work`, with its exit code.
    fn catch_up(&self) -> (i32, Value) {
        self.catch_up_with(&[])
    }
    /// `catch_up` with `flags` added.
    fn catch_up_with(&self, flags: &[&str]) -> (i32, Value) {
        let output = self.run_catch_up(&std::env::var("PATH").unwrap(), flags);
        let stdout = String::from_utf8(output.stdout).unwrap();
        let value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
            panic!("{e}: {stdout} {}", String::from_utf8_lossy(&output.stderr))
        });
        (output.status.code().unwrap(), value)
    }
    /// `catch_up` while `file` is saved with `text` when Git is asked for
    /// the first new version: after the last look at the whole round, before
    /// that version is renamed into place. Returns what catch-up said.
    fn catch_up_while_saving(&self, file: &str, text: &str) -> String {
        let bin = self.base.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let edit = self.base.join("edit");
        fs::write(&edit, text).unwrap();
        support::write_executable(
            bin.join("git"),
            format!(
                "#!/bin/sh\nPATH=\"${{PATH#*:}}\"\ncase \" $* \" in *' cat-file blob '*) [ ! -e '{edit}' ] || mv '{edit}' '{file}';; esac\nexec git \"$@\"\n",
                edit = edit.display(),
                file = self.work().join(file).display(),
            ),
        );
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let output = self.run_catch_up(&path, &[]);
        assert!(!edit.exists(), "nothing was saved while catch-up ran");
        let said = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned();
        assert!(!output.status.success(), "{said}");
        said
    }
    fn run_catch_up(&self, path: &str, flags: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("PATH", path)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(["catch-up", "--json", "--root"])
            .arg(self.work())
            .args(flags)
            .output()
            .unwrap()
    }
    /// HEAD, the index and every file's bytes: what a refused round must
    /// leave exactly as it was.
    fn snapshot(&self) -> (String, String, Vec<(String, String)>) {
        let work = self.work();
        let mut files: Vec<(String, String)> = fs::read_dir(&work)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != ".git")
            .map(|name| (name.clone(), self.read(&name)))
            .collect();
        files.sort();
        (
            git_out(&work, &["rev-parse", "HEAD"]),
            git_out(&work, &["ls-files", "-s"]),
            files,
        )
    }
}

#[test]
fn files_nobody_edits_take_the_new_version_and_an_edit_gets_the_change_merged_in() {
    let world = World::new();
    let work = world.work();
    let edited = B.replace("seven", "seven, edited here");
    fs::write(work.join("b.txt"), &edited).unwrap();
    fs::write(work.join("local.txt"), "local\n").unwrap();
    git_out(&work, &["add", "local.txt"]);
    git_out(&work, &["commit", "-q", "-m", "local"]);
    let head = git_out(&work, &["rev-parse", "HEAD"]);
    let theirs = world.upstream(&[
        ("a.txt", Some("a, upstream\n")),
        ("b.txt", Some(&B.replace("one", "one, upstream"))),
        ("c.txt", None),
        ("dir/new.txt", Some("new\n")),
    ]);

    let (code, out) = world.catch_up();
    assert_eq!(code, 0, "{out}");
    assert_eq!(out["result"], "moved", "{out}");
    assert_eq!(out["merged"], json!(["b.txt"]), "{out}");
    assert_eq!(
        out["taken"],
        json!(["a.txt", "c.txt", "dir/new.txt"]),
        "{out}"
    );
    assert_eq!(world.read("a.txt"), "a, upstream\n");
    assert_eq!(world.read("dir/new.txt"), "new\n");
    assert!(!work.join("c.txt").exists());
    assert_eq!(
        world.read("b.txt"),
        B.replace("one", "one, upstream")
            .replace("seven", "seven, edited here"),
        "the incoming change merged into the uncommitted edit"
    );
    let commit = out["commit"].as_str().unwrap();
    assert_eq!(git_out(&work, &["rev-parse", "HEAD"]), commit);
    assert_eq!(
        git_out(&work, &["rev-parse", "HEAD^1", "HEAD^2"]),
        format!("{head}\n{theirs}")
    );
    assert_eq!(git_out(&work, &["status", "--porcelain"]), "M b.txt");
    let diff = git_out(&work, &["diff", "-U0", "HEAD", "--", "b.txt"]);
    assert!(diff.ends_with("-seven\n+seven, edited here"), "{diff}");

    let (code, out) = world.catch_up();
    assert_eq!(
        (code, out["result"].as_str()),
        (0, Some("up_to_date")),
        "{out}"
    );
}

#[test]
fn with_no_commits_of_its_own_the_branch_fast_forwards_and_keeps_the_mode() {
    let world = World::new();
    let work = world.work();
    let other = world.base.join("other");
    fs::set_permissions(other.join("a.txt"), fs::Permissions::from_mode(0o755)).unwrap();
    let theirs = world.upstream(&[("a.txt", Some("#!/bin/sh\n"))]);

    let (code, out) = world.catch_up();
    assert_eq!((code, out["result"].as_str()), (0, Some("moved")), "{out}");
    assert_eq!(
        git_out(&work, &["rev-parse", "HEAD"]),
        theirs,
        "a fast-forward"
    );
    let mode = fs::metadata(work.join("a.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o111,
        0o111,
        "executable, as Git's mode says: {mode:o}"
    );
    assert_eq!(git_out(&work, &["status", "--porcelain"]), "");
}

#[test]
fn a_change_that_conflicts_with_an_edit_writes_and_moves_nothing() {
    let world = World::new();
    let work = world.work();
    fs::write(work.join("b.txt"), B.replace("one", "one, edited here")).unwrap();
    world.upstream(&[
        ("a.txt", Some("a, upstream\n")),
        ("b.txt", Some(&B.replace("one", "one, upstream"))),
    ]);
    let before = world.snapshot();

    let (code, out) = world.catch_up();
    assert_eq!(code, 1, "{out}");
    assert_eq!(out["result"], "waiting", "{out}");
    assert_eq!(
        out["left"],
        json!([{"path": "b.txt", "why": "edit_conflicts"}]),
        "{out}"
    );
    assert_eq!(
        world.snapshot(),
        before,
        "not even a.txt, which nobody edits, was taken"
    );
}

#[test]
fn an_untracked_file_upstream_adds_differently_and_an_edited_file_it_deletes_hold_the_round() {
    let world = World::new();
    let work = world.work();
    fs::write(work.join("new.txt"), "mine\n").unwrap();
    fs::write(work.join("c.txt"), "c, edited here\n").unwrap();
    world.upstream(&[("new.txt", Some("theirs\n")), ("c.txt", None)]);
    let before = world.snapshot();

    let (code, out) = world.catch_up();
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out["left"],
        json!([
            {"path": "c.txt", "why": "deleted_upstream"},
            {"path": "new.txt", "why": "untracked_differs"},
        ]),
        "{out}"
    );
    assert_eq!(world.snapshot(), before);
}

#[test]
fn commits_that_conflict_with_the_incoming_ones_hold_the_round() {
    let world = World::new();
    let work = world.work();
    fs::write(work.join("a.txt"), "a, committed here\n").unwrap();
    git_out(&work, &["commit", "-q", "-am", "local"]);
    world.upstream(&[("a.txt", Some("a, upstream\n"))]);
    let before = world.snapshot();

    let (code, out) = world.catch_up();
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out["left"],
        json!([{"path": "a.txt", "why": "commits_conflict"}]),
        "{out}"
    );
    assert_eq!(world.snapshot(), before);
}

/// A commit here whose reviewed version landed upstream differently, and a
/// change upstream to a file a commit here deleted: with --upstream-wins,
/// the incoming side of both, and an uncommitted edit still merged into.
#[test]
fn with_upstream_wins_the_incoming_side_settles_a_conflict_between_commits() {
    let world = World::new();
    let work = world.work();
    fs::write(work.join("a.txt"), "a, committed here\n").unwrap();
    fs::remove_file(work.join("c.txt")).unwrap();
    git_out(&work, &["commit", "-q", "-am", "local"]);
    fs::write(work.join("b.txt"), B.replace("seven", "seven, edited here")).unwrap();
    let upstream = world.upstream(&[
        ("a.txt", Some("a, as it landed\n")),
        ("b.txt", Some(&B.replace("one", "one, upstream"))),
        ("c.txt", Some("c, upstream\n")),
    ]);

    let (code, out) = world.catch_up_with(&["--upstream-wins"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out["result"], "moved", "{out}");
    assert_eq!(world.read("a.txt"), "a, as it landed\n");
    assert_eq!(world.read("c.txt"), "c, upstream\n");
    assert_eq!(
        world.read("b.txt"),
        B.replace("one", "one, upstream")
            .replace("seven", "seven, edited here")
    );
    let head = git_out(&work, &["rev-parse", "HEAD"]);
    assert_eq!(
        git_out(&work, &["rev-parse", &format!("{head}^2")]),
        upstream
    );
    assert_eq!(
        git_out(&work, &["status", "--porcelain"]),
        "M b.txt",
        "only the edit is a change; the index holds the merged versions"
    );
}

/// A rename against a rename is no conflict --upstream-wins settles: the
/// round still waits and changes nothing.
#[test]
fn upstream_wins_still_waits_on_a_conflict_that_is_not_about_content() {
    let world = World::new();
    let work = world.work();
    git_out(&work, &["mv", "a.txt", "here.txt"]);
    git_out(&work, &["commit", "-q", "-m", "local rename"]);
    let other = world.base.join("other");
    git_out(&other, &["mv", "a.txt", "there.txt"]);
    git_out(&other, &["commit", "-q", "-m", "upstream rename"]);
    git_out(&other, &["push", "-q", "origin", "trunk"]);
    let before = world.snapshot();

    let (code, out) = world.catch_up_with(&["--upstream-wins"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(out["result"], "waiting", "{out}");
    assert_eq!(out["left"][0]["why"], "commits_conflict", "{out}");
    assert_eq!(world.snapshot(), before);
}

/// With --upstream-wins, an uncommitted edit that conflicts with the
/// incoming change still holds the round, and nothing is written: keeping
/// the edit's whole hunk would undo the incoming lines in the working tree
/// while the branch holds them (issue #877, how sync-trunk.sh's
/// `merge-file --ours` left the shared checkout unable to build).
#[test]
fn an_edit_that_conflicts_with_the_incoming_change_is_never_written_over() {
    let world = World::new();
    let work = world.work();
    let edited = B.replace("one\ntwo", "one, edited here\ntwo");
    fs::write(work.join("b.txt"), &edited).unwrap();
    world.upstream(&[
        ("a.txt", Some("a, upstream\n")),
        (
            "b.txt",
            Some(&B.replace("one\ntwo", "one, upstream\ntwo, upstream")),
        ),
    ]);
    let before = world.snapshot();

    let (code, out) = world.catch_up_with(&["--upstream-wins"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out["left"],
        json!([{"path": "b.txt", "why": "edit_conflicts"}]),
        "{out}"
    );
    assert_eq!(
        world.snapshot(),
        before,
        "neither side's lines were dropped"
    );
    assert_eq!(world.read("b.txt"), edited);
}

/// An edit saved while catch-up writes its files is not written over: the
/// file is left alone and named, the branch stays, and the next run merges
/// the edit or waits for it. `b.txt` once without an edit before the run and
/// once with one; `c.txt` is deleted upstream.
#[test]
fn an_edit_saved_while_the_files_are_written_is_kept_and_named() {
    let late = B.replace("seven", "seven, edited late");
    let early = B.replace("seven", "seven, edited early");
    let b = B.replace("one", "one, upstream");
    for (file, before, saved, incoming, next) in [
        ("b.txt", B, late.as_str(), Some(b.as_str()), "moved"),
        ("b.txt", &early, &late, Some(&b), "moved"),
        ("c.txt", "c\n", "c, edited late\n", None, "waiting"),
    ] {
        let world = World::new();
        fs::write(world.work().join(file), before).unwrap();
        let head = world.snapshot().0;
        world.upstream(&[("a.txt", Some("a, upstream\n")), (file, incoming)]);

        let said = world.catch_up_while_saving(file, saved);
        assert_eq!(world.read(file), saved, "{said}");
        assert!(
            said.contains(file) && said.contains("left as it is"),
            "{said}"
        );
        assert_eq!(world.snapshot().0, head);

        let (_, out) = world.catch_up();
        assert_eq!(out["result"], json!(next), "{out}");
        let kept = match next {
            "moved" => saved.replace("one", "one, upstream"),
            _ => saved.to_owned(),
        };
        assert_eq!(world.read(file), kept);
    }
}

/// A round's deadline is the caller's to set, within bounds: a refused
/// value changes nothing.
#[test]
fn a_timeout_out_of_bounds_is_refused_and_one_in_bounds_catches_up() {
    let world = World::new();
    world.upstream(&[("a.txt", Some("a, upstream\n"))]);
    let before = world.snapshot();
    for refused in ["0", "3601"] {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(world.base.join("state"))
            .args(["catch-up", "--timeout-s", refused, "--root"])
            .arg(world.work())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && said.contains("1 to 3600"),
            "{said}"
        );
        assert_eq!(world.snapshot(), before);
    }
    let (code, out) = world.catch_up_with(&["--timeout-s", "30"]);
    assert_eq!((code, &out["result"]), (0, &json!("moved")), "{out}");
}

/// The real coordinator and the real Claude Code hook: Alice's edit is
/// journaled as hers, catch-up merges the incoming change into it, and her
/// next prompt carries the message saying so.
#[test]
fn the_session_whose_edit_was_merged_into_hears_it_at_its_next_prompt() {
    let world = World::new();
    let work = world.work();
    let state = world.base.join("state");
    let _daemon = support::coordinator(&state);
    let hook = |event: Value| {
        let output = support::hook_call(&state, "claude-code", "work", &work, &[], &event);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let lifecycle = |name: &str| {
        let mut event = json!({"session_id": ALICE, "transcript_path": "/dev/null",
                               "cwd": work, "hook_event_name": name});
        match name {
            "SessionStart" => event["source"] = json!("startup"),
            _ => event["prompt"] = json!("continue"),
        }
        event
    };
    hook(lifecycle("SessionStart"));
    let file = work.join("b.txt");
    let edit = json!({"file_path": file, "old_string": "seven", "new_string": "seven, Alice's"});
    let mut event = json!({"session_id": ALICE, "cwd": work, "hook_event_name": "PreToolUse",
                           "tool_name": "Edit", "tool_use_id": "e1", "tool_input": edit});
    hook(event.clone());
    fs::write(&file, B.replace("seven", "seven, Alice's")).unwrap();
    event["hook_event_name"] = json!("PostToolUse");
    hook(event);
    hook(lifecycle("UserPromptSubmit"));
    world.upstream(&[("b.txt", Some(&B.replace("one", "one, upstream")))]);

    let (code, out) = world.catch_up();
    assert_eq!((code, out["result"].as_str()), (0, Some("moved")), "{out}");
    let alice = format!("claude-code.{ALICE}");
    assert_eq!(out["told"], json!([alice]), "{out}");

    let prompt = hook(lifecycle("UserPromptSubmit"));
    assert!(
        prompt.contains(
            "langspan catch-up merged origin/trunk's change to b.txt into your uncommitted edit"
        ),
        "{prompt}"
    );
}
