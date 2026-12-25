#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT},
    own_folders::{World, said},
    support::{self, git},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";

fn is_in(repository: &Path, commit: &str) -> bool {
    support::try_git(repository, &["cat-file", "-e", commit]).0
}

#[test]
fn a_folder_outlives_what_the_persons_repository_tidies_away() {
    let world = World::new();
    let person = world.person();
    git(&person, &["checkout", "-q", "-b", "short"]);
    fs::write(person.join("short.txt"), "x\n").unwrap();
    git(&person, &["add", "."]);
    git(&person, &["commit", "-qm", "on a branch"]);
    git(&person, &["checkout", "-q", "main"]);
    world.on();
    let daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    drop(daemon);
    git(&folder, &["checkout", "-q", "--detach", "short"]);
    let short = git(&person, &["rev-parse", "short"]);

    git(&person, &["branch", "-q", "-D", "short"]);
    git(&person, &["reflog", "expire", "--expire=now", "--all"]);
    git(&person, &["gc", "-q", "--prune=now"]);
    assert!(is_in(&folder, short.trim()));
    git(&folder, &["fsck", "--connectivity-only"]);
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    let text = world.commit(&folder, "a.txt", "a.txt");
    assert!(text.contains("you did not make it here"), "{text}");
    let base = git(&folder, &["rev-parse", "origin/main"]);
    git(&folder, &["checkout", "-q", "--detach", base.trim()]);
    fs::write(folder.join("b.txt"), "x\n").unwrap();
    world.commit(&folder, "b.txt", "b.txt");
    let _daemon = world.coordinator();
    world.lands("the piece to land", "b.txt");
    assert!(!world.has("short.txt") && !world.has("a.txt"));
}

#[test]
fn the_persons_hooks_and_names_are_in_a_folder_too() {
    let world = World::new();
    let person = world.person();
    let ran = world.base.join("ran");
    for hook in ["pre-commit", "pre-push"] {
        let text = format!("#!/bin/sh\necho {hook} >> '{}'\n", ran.display());
        support::write_executable(person.join(".git/hooks").join(hook), &text);
    }
    git(&person, &["branch", "topic"]);
    world.on();
    let _daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    let same = |name: &str| {
        let name = ["rev-parse", name];
        assert_eq!(git(&folder, &name), git(&person, &name), "{name:?}");
    };
    same("topic");
    same("origin/main");
    world.piece(&folder, "a.txt");
    assert_eq!(fs::read_to_string(&ran).unwrap(), "pre-commit\n");
    world.lands("the piece to land", "a.txt");
    let hub = world.base.join("hub");
    let main = git(&hub, &["rev-parse", "main"]);
    support::wait_until("the push to note its result", LIMIT, || {
        git(&person, &["rev-parse", "origin/main"]) == main
    });
    fs::remove_file(&ran).unwrap();
    world.piece(&folder, "b.txt");
    same("origin/main");
    let push = [
        "push",
        "-q",
        hub.to_str().unwrap(),
        "HEAD:refs/heads/by-hand",
    ];
    let (pushed, text) = crate::own_folders::said(world.command("git", &folder).args(push));
    assert!(pushed, "{text}");
    assert!(fs::read_to_string(&ran).unwrap().contains("pre-push"));
}

#[test]
fn a_folder_has_the_settings_that_the_persons_checkout_has() {
    let world = World::new();
    let (person, base) = (world.person(), &world.base);
    let at = fs::canonicalize(&person).unwrap();
    let everywhere = format!(
        "[user]\n\tuseConfigOnly = true\n\temail = private@example.invalid\n[includeIf \"gitdir:{}/\"]\n\tpath = work\n",
        at.display()
    );
    fs::write(base.join("gitconfig"), everywhere).unwrap();
    let ran = base.join("ran");
    let hook = format!("#!/bin/sh\necho ran > '{}'\n", ran.display());
    fs::create_dir_all(base.join("hooks")).unwrap();
    support::write_executable(base.join("hooks/pre-commit"), &hook);
    let work = format!(
        "[user]\n\temail = work@example.invalid\n[core]\n\thooksPath = {}\n[filter \"x\"]\n\tclean = sed s/plain/coded/\n\tsmudge = sed s/coded/plain/\n",
        base.join("hooks").display()
    );
    fs::write(base.join("work"), work).unwrap();
    world.project(&[(".gitattributes", "*.x filter=x\n"), ("old.x", "coded\n")]);
    git(&person, &["config", "--unset", "user.email"]);
    world.on();
    let _daemon = world.coordinator();
    let folder = world.folder("one");
    fs::write(folder.join("old.x"), "plain, unfinished\n").unwrap();
    fs::write(folder.join("new.x"), "plain\n").unwrap();
    world.commit(&folder, "new.x", "new");
    world.lands("the piece to land", "new");
    let hub = base.join("hub");
    assert_eq!(
        git(&hub, &["log", "-1", "--format=%ae"]),
        "work@example.invalid\n"
    );
    assert_eq!(git(&hub, &["show", "main:new.x"]), "coded\n");
    git(&folder, &["config", "core.hooksPath", "own"]);
    assert_eq!(git(&folder, &["config", "core.hooksPath"]), "own\n");
    assert!(ran.exists(), "the hook that is only for this place");
    let left = fs::read_to_string(folder.join("old.x")).unwrap();
    assert_eq!(left, "plain, unfinished\n");
    let kept = git(&person, &["log", "--all", "-p", "--format=", "--", "old.x"]);
    assert!(!kept.contains("plain"), "{kept}");
}

#[test]
fn a_folder_has_the_part_of_the_project_that_the_person_has() {
    let world = World::new();
    let person = world.person();
    world.project(&[("far/a.txt", "a\n"), ("near/b.txt", "b\n")]);
    git(&person, &["sparse-checkout", "set", "near"]);
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.folder("one"), world.folder("two"));
    let is_part = |folder: &Path| {
        assert!(folder.join("near/b.txt").exists() && !folder.join("far").exists());
        let status = git(folder, &["status", "--porcelain"]);
        assert_eq!(status, "");
    };
    is_part(&one);
    world.piece(&one, "near/one.txt");
    world.piece(&two, "near/two.txt");
    world.lands("both to land", "near/two.txt");
    is_part(&two);
    git(
        &world.base.join("hub"),
        &["cat-file", "-e", "main:far/a.txt"],
    );
}

#[test]
fn refs_come_in_one_file_and_a_repository_inside_stays_where_it_is() {
    let world = World::new();
    let person = world.person();
    world.project(&[("inner/a.txt", "a\n"), ("inner/b.txt", "b\n")]);
    git(&person, &["branch", "topic"]);
    git(&person, &["tag", "-a", "-m", "v1", "v1"]);
    git(&person.join("inner"), &["init", "-q"]);
    world.on();
    let folder = world.folder("one");
    assert!(folder.join("inner/a.txt").exists());
    assert!(!folder.join("inner/.git").exists());
    let refs = |at: &Path| git(at, &["for-each-ref", "refs/heads", "refs/tags"]);
    assert_eq!(refs(&folder), refs(&person));
    let loose = folder.join(".git/refs/heads");
    assert_eq!(fs::read_dir(loose).unwrap().count(), 0);
}

#[test]
fn a_folder_goes_only_when_the_persons_repository_has_all_of_it() {
    let world = World::new();
    world.on();
    let daemon = world.coordinator();
    let person = world.person();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    world.piece(&folder, "a.txt");
    world.lands("the piece to land", "a.txt");
    git(&folder, &["config", "core.hooksPath", "/dev/null"]);
    drop(daemon);
    git(&folder, &["checkout", "-q", "-b", "aside"]);
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "aside"]);
    let aside = git(&folder, &["rev-parse", "HEAD"]);
    git(&folder, &["checkout", "-q", "--detach", "HEAD^"]);
    let _daemon = world.coordinator();
    fs::write(folder.join("shared.txt"), "stashed\n").unwrap();
    git(&folder, &["stash", "-q"]);
    assert!(!is_in(&person, aside.trim()));

    agent.event("SessionEnd", &person, "", &json!({}));
    let ended = world.notes(&folder).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    let stays = |why: &str| {
        let two = world.agent("0b0b0b0b-2222-4222-8222-000000000002");
        let other = two.sent_away();
        two.event("SessionEnd", &person, "", &json!({}));
        support::wait_until("another folder to go", LIMIT, || !other.exists());
        assert!(folder.join(".git/HEAD").exists(), "{why}");
    };
    stays("a stash and a branch are only here");
    stays("a stash and a branch are only here");
    git(&folder, &["stash", "drop", "-q"]);
    stays("a branch is only here");
    git(&folder, &["branch", "-q", "-D", "aside"]);
    support::wait_until("the folder to go", LIMIT, || !folder.exists());
    assert!(is_in(&person, aside.trim()));
    support::wait_until("its refs to go", LIMIT, || {
        git(&person, &["for-each-ref", "refs/langspan/folder"]).is_empty()
    });
}

#[test]
fn a_folder_gets_files_as_they_are_committed_and_no_others() {
    let world = World::new();
    let person = world.person();
    fs::write(person.join(".git/info/exclude"), "secret.txt\n").unwrap();
    git(
        &person,
        &["update-index", "--assume-unchanged", "notes0.txt"],
    );
    git(&person, &["update-index", "--skip-worktree", "notes1.txt"]);
    for file in [
        "notes0.txt",
        "notes1.txt",
        "notes2.txt",
        "secret.txt",
        "new.txt",
    ] {
        fs::write(person.join(file), "the person's own\n").unwrap();
    }
    git(&person, &["add", "new.txt"]);
    world.on();
    let _daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    for file in ["notes0.txt", "notes1.txt", "notes2.txt"] {
        assert_eq!(fs::read_to_string(folder.join(file)).unwrap(), "a\nb\nc\n");
    }
    assert!(!folder.join("secret.txt").exists() && !folder.join("new.txt").exists());
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
    fs::write(folder.join("shared.txt"), "mine\n").unwrap();
    let theirs = fs::read_to_string(person.join("shared.txt")).unwrap();
    assert_eq!(theirs, "one\ntwo\nthree\n");
}

#[test]
fn a_directory_that_is_shared_whole_brings_nothing_else_along() {
    let world = World::new();
    let person = world.person();
    let deep = |file: &str| format!("deep/{file}");
    let own = [
        "same/x/a.txt",
        "ignored/a.txt",
        "changed/a.txt",
        "utf16.txt",
    ];
    let files = own.map(deep);
    let long_ago = std::time::SystemTime::now() - LIMIT;
    for file in &files {
        world.put(&[(file, "a\n")]);
        let file = fs::File::options().append(true).open(person.join(file));
        file.unwrap().set_modified(long_ago).unwrap();
    }
    world.project(&[(".gitignore", "secret*\n")]);
    let encoded = "utf16.txt working-tree-encoding=UTF-16LE\n";
    world.put(&[("deep/.gitattributes", encoded)]);
    git(&person, &["add", "deep/.gitattributes"]);
    git(&person, &["commit", "-q", "--no-verify", "-m", "encoded"]);
    git(&person, &["push", "-q", "origin", "main"]);
    world.put(&[
        ("deep/ignored/secret/key", "s\n"),
        ("deep/ignored/x/secret.txt", "s\n"),
        ("deep/same/y/new.txt", "n\n"),
        ("deep/changed/a.txt", "b\n"),
    ]);
    std::os::unix::fs::symlink("same", person.join("deep/link")).unwrap();
    world.on();
    let _daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    let ls = |at: &Path, args: &[&str]| git(at, &[&["ls-files"], args].concat());
    assert_eq!(ls(&folder, &["--others"]), "");
    assert_eq!(ls(&folder, &["--modified"]), "");
    for file in &files[..3] {
        assert_eq!(
            fs::read_to_string(folder.join(file)).unwrap(),
            "a\n",
            "{file}"
        );
    }
    assert_eq!(fs::read(folder.join(&files[3])).unwrap(), b"a\0\n\0");
    git(&folder, &["update-index", "--really-refresh"]);
    assert_eq!(git(&folder, &["status", "--porcelain", "--ignored"]), "");
}

pub(super) fn subagent(agent: &Agent, id: &str, phase: &str, tool: &str, input: &Value) -> String {
    let said = agent.event_with(
        phase,
        &agent.world.person(),
        (tool, input),
        &json!({"agent_id": id, "agent_type": "general-purpose"}),
    );
    let output = &said["hookSpecificOutput"];
    let said = output["permissionDecisionReason"].as_str();
    said.or(output["additionalContext"].as_str())
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn subagents_folder(agent: &Agent, id: &str) -> PathBuf {
    let input = json!({"file_path": agent.world.person().join("mine.txt"), "content": "x\n"});
    let refusal = subagent(agent, id, "PreToolUse", "Write", &input);
    agent.sent_away_in(&refusal)
}

fn folders(world: &World) -> usize {
    let all = fs::read_dir(world.base.join("state/folders"));
    let all = all.into_iter().flatten().flatten();
    all.flat_map(|one| fs::read_dir(one.path()).unwrap())
        .count()
}

#[test]
fn a_subagent_gets_a_folder_at_its_first_write_and_it_goes_with_its_parent() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    let agent = world.agent(ONE);
    let nothing = json!({});
    for id in ["reads", "writes", "leaves"] {
        subagent(&agent, id, "SubagentStart", "", &nothing);
    }
    let read = json!({"file_path": person.join("shared.txt")});
    subagent(&agent, "reads", "PreToolUse", "Read", &read);
    subagent(
        &agent,
        "reads",
        "PreToolUse",
        "Bash",
        &json!({"command": "git log -1; grep -rn one ."}),
    );
    assert_eq!(folders(&world), 0);

    let (writes, leaves) = (
        subagents_folder(&agent, "writes"),
        subagents_folder(&agent, "leaves"),
    );
    let own = agent.sent_away();
    assert!(writes != leaves && writes != own && leaves != own);
    assert_eq!(folders(&world), 3);

    world.during("[ ! -f a.txt ] || { echo 'error: a.txt is bad'; exit 1; }\n");
    subagent(&agent, "writes", "SubagentStop", "", &nothing);
    subagent(&agent, "leaves", "SubagentStop", "", &nothing);
    world.piece(&leaves, "a.txt");
    let mut told = String::new();
    support::wait_until("the parent to be told", LIMIT, || {
        let said = agent.event("UserPromptSubmit", &person, "", &json!({}));
        told += &said.to_string();
        told.contains("fails the check")
    });
    assert!(
        told.contains(leaves.file_name().unwrap().to_str().unwrap()),
        "{told}"
    );
    fs::remove_file(world.base.join("during")).unwrap();
    let ended = world.notes(&writes).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    world.piece(&writes, "b.txt");
    world.lands("the other piece to land", "b.txt");
    assert!(writes.exists(), "its parent can call it again");

    agent.event("SessionEnd", &person, "", &json!({}));
    support::wait_until("the finished folder to go", LIMIT, || !writes.exists());
    assert!(leaves.join("a.txt").exists(), "its piece is not on main");
}

#[test]
fn a_folder_asks_git_nothing_twice() {
    let world = World::new();
    world.folder("first");
    let trace = world.base.join("trace");
    let path = world.place_for("second");
    let mut make = world.command(support::langspan_executable(), &world.person());
    make.args(["line", "folder"]).arg(path);
    let (made, text) = said(make.env("GIT_TRACE2_EVENT", &trace));
    assert!(made, "{text}");
    let trace = fs::read_to_string(trace).unwrap();
    let asked = trace.lines().filter_map(|event| {
        let event: serde_json::Value = serde_json::from_str(event).unwrap();
        let is_ours = !event["sid"].as_str().unwrap().contains('/');
        (event["event"] == "start" && is_ours).then(|| event["argv"].to_string())
    });
    let asked: Vec<_> = asked.collect();
    assert_eq!(asked.len(), 23, "{asked:#?}");
}

#[test]
fn a_move_of_main_is_told_in_a_folder_though_the_one_before_had_nothing_new() {
    let world = World::new();
    world.project(&[("shared.txt", "one\n")]);
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    agent.write(&folder.join("shared.txt"), "mine\n").unwrap();
    let prompt = || agent.event("UserPromptSubmit", &folder, "", &json!({}));
    let known = world.base.join("state/main-moved");
    support::wait_until("nothing new to be noted", LIMIT, || {
        let said = prompt().to_string();
        assert!(!said.contains("moved under your work"), "{said}");
        known.exists()
    });
    world.main_gets_text("shared.txt", "theirs\n");
    git(&world.person(), &["fetch", "-q"]);
    let said = prompt().to_string();
    assert!(said.contains("moved under your work"), "{said}");
}
