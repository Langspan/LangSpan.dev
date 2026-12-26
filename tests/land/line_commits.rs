#![cfg(unix)]

use super::line_by_itself::LIMIT;
use super::own_folders::{World, said};
use crate::support::{self, git};
use std::{
    fs,
    process::{Child, Command, Stdio},
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";

impl World {
    pub(crate) fn made(&self, file: &str, text: &str) -> String {
        let person = self.person();
        fs::write(person.join(file), text).unwrap();
        self.commit(&person, file, file);
        git(&person, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    pub(crate) fn landing(&self, commits: &[&str]) -> Command {
        let mut command = self.command(support::langspan_executable(), &self.person());
        command.arg("land").args(commits);
        command
    }

    pub(crate) fn land(&self, commits: &[&str]) -> (bool, String) {
        said(&mut self.landing(commits))
    }

    fn on_hub(&self, file: &str) -> String {
        let hub = self.base.join("hub");
        git(&hub, &["show", &format!("main:{file}")])
    }

    pub(crate) fn is_checked(&self, commit: &str) -> Child {
        let _ = fs::remove_file(self.base.join("at"));
        self.holds_the_check();
        let mut landing = self.landing(&[commit]);
        let landing = landing.stdout(Stdio::null()).stderr(Stdio::null());
        let landing = landing.spawn().unwrap();
        support::wait_until("the check to run", LIMIT, || self.base.join("at").exists());
        landing
    }

    pub(crate) fn check_goes_on(&self) {
        fs::write(self.base.join("go"), "").unwrap();
    }
}

#[test]
fn named_commits_land_once_and_the_checkout_stays_as_it_is() {
    let world = World::new();
    let person = world.person();
    let (one, two) = (world.made("one.txt", "1\n"), world.made("two.txt", "2\n"));
    fs::write(person.join("shared.txt"), "somebody is at work here\n").unwrap();
    let state = || {
        let status = git(&person, &["status", "--porcelain"]);
        (git(&person, &["rev-parse", "HEAD"]), status)
    };
    let before = state();
    let (done, said) = world.land(&[&two]);
    assert!(done && said.contains("is on main"), "{said}");
    assert_eq!(world.on_main(), ["two.txt", "base"], "only what was named");
    for _ in 0..2 {
        let (done, said) = world.land(&[&one, &two]);
        assert!(done && said.contains("is on main"), "{said}");
        assert_eq!(world.on_main(), ["one.txt", "two.txt", "base"]);
    }
    assert_eq!(state(), before);
}

#[test]
fn a_commit_that_fails_the_check_stays_out_and_may_be_tried_again() {
    let world = World::new();
    let good = world.made("good.txt", "good\n");
    let bad = world.made("bad.txt", "BROKEN\n");
    for commits in [&[&*good, &*bad][..], &[&bad]] {
        let (done, said) = world.land(commits);
        assert!(!done && said.contains("error: broken"), "{said}");
        assert_eq!(world.on_main(), ["good.txt", "base"]);
    }
    git(&world.person(), &["reset", "-q", "--hard", &good]);
    let repaired = world.made("bad.txt", "repaired\n");
    let (done, said) = world.land(&[&repaired]);
    assert!(done, "{said}");
    assert_eq!(world.on_hub("bad.txt"), "repaired\n");
}

#[test]
fn a_commit_that_clashes_names_the_files() {
    let world = World::new();
    let mine = world.made("shared.txt", "mine\ntwo\nthree\n");
    let other = world.cloned("hub", "other");
    fs::write(other.join("shared.txt"), "theirs\ntwo\nthree\n").unwrap();
    world.commit(&other, "shared.txt", "theirs");
    git(&other, &["push", "-q", "origin", "main"]);
    let (done, said) = world.land(&[&mine]);
    assert!(!done && said.contains("shared.txt"), "{said}");
    assert_eq!(world.on_main(), ["theirs", "base"]);
    let (done, said) = world.land(&["nothing"]);
    assert!(!done && said.contains("no commit nothing"), "{said}");
}

#[test]
fn a_landing_waits_for_the_one_before_it_and_follows_one_that_was_killed() {
    let world = World::new();
    let (one, two) = (world.made("one.txt", "1\n"), world.made("two.txt", "2\n"));
    let mut first = world.is_checked(&one);
    let mut second = world.landing(&[&two]).spawn().unwrap();
    first.kill().unwrap();
    first.wait().unwrap();
    world.check_goes_on();
    assert!(second.wait().unwrap().success());
    assert_eq!(world.on_main(), ["two.txt", "base"], "only what was named");
}

#[test]
fn while_the_line_is_off_only_the_named_commits_land() {
    let world = World::new();
    world.on();
    let daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    world.during("echo error: no; exit 1\n");
    world.piece(&folder, "waits.txt");
    support::wait_until("the lander to try", LIMIT, || {
        world.lander_said().contains("goes on trying")
    });
    assert!(world.line(&world.person(), &["off"]).0);
    drop(daemon);
    world.during("");
    let (done, said) = world.land(&[&world.made("one.txt", "1\n")]);
    assert!(done && said.contains("1 piece(s) wait"), "{said}");
    assert_eq!(world.on_main(), ["one.txt", "base"]);

    let mut killed = world.is_checked(&world.made("two.txt", "2\n"));
    let (on, said) = world.switches_on(&[]);
    assert!(!on && said.contains("a landing is at work"), "{said}");
    killed.kill().unwrap();
    killed.wait().unwrap();
    world.check_goes_on();
    world.on();
    let _daemon = world.coordinator();
    world.lands("the piece that waited", "waits.txt");
}

#[test]
fn the_check_is_the_one_of_main_and_not_of_what_it_checks() {
    let world = World::new();
    let gate = |command: &str| {
        format!(r#"{{"version":1,"onto":"main","gate":[{command}],"policy":["tools"]}}"#)
    };
    let own_tree = gate(r#""sh","checks/own_tree.sh""#);
    world.project(&[
        (".langspan/land.json", &own_tree),
        (
            "checks/own_tree.sh",
            "cd \"$(dirname \"$0\")/..\"\nsh check.sh\n",
        ),
    ]);
    world.agrees();
    let (done, said) = world.land(&[&world.made("one.txt", "1\n")]);
    assert!(!done && said.contains("main itself fails"), "{said}");

    world.project(&[
        (".langspan/land.json", &gate(r#""sh","gate/run.sh""#)),
        (
            "gate/run.sh",
            "exec sh \"$(dirname \"$0\")/../tools/all.sh\"\n",
        ),
        ("tools/all.sh", "! grep -rn BROKEN --include='*.txt' .\n"),
    ]);
    world.agrees();
    let main = world.on_main();
    let person = world.person();
    git(&person, &["fetch", "-q", "origin"]);
    for (file, text) in [
        (".langspan/land.json", gate(r#""true""#)),
        ("gate/run.sh", "exit 0\n".into()),
        ("tools/all.sh", "exit 0\n".into()),
    ] {
        git(&person, &["reset", "-q", "--hard", "origin/main"]);
        fs::write(person.join("bad.txt"), "BROKEN\n").unwrap();
        git(&person, &["add", "bad.txt"]);
        let (done, said) = world.land(&[&world.made(file, &text)]);
        assert!(!done && said.contains("BROKEN"), "{file}: {said}");
        assert_eq!(world.on_main(), main, "{file}");
    }
}

#[test]
fn a_commit_on_a_newer_main_does_not_clash_with_an_older_line() {
    let world = World::new();
    world.on();
    let daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    world.during("echo error: no; exit 1\n");
    world.piece(&folder, "waits.txt");
    support::wait_until("the lander to try", LIMIT, || {
        world.lander_said().contains("goes on trying")
    });
    drop(daemon);
    world.during("");
    world.project(&[("shared.txt", "new\ntwo\nthree\n")]);
    let (done, said) = world.land(&[&world.made("shared.txt", "newer\ntwo\nthree\n")]);
    assert!(done, "{said}");
    assert!(world.on_hub("shared.txt").starts_with("newer"));
    assert!(world.on_main().iter().any(|piece| piece == "waits.txt"));
}

#[test]
fn a_commit_that_could_not_land_does_not_go_along_with_the_next() {
    let world = World::new();
    world.during("echo error: no; exit 1\n");
    let one = world.made("one.txt", "1\n");
    let (done, said) = world.land(&[&one]);
    assert!(!done && said.contains("main itself fails"), "{said}");
    world.during("");
    git(&world.person(), &["reset", "-q", "--hard", "HEAD^"]);
    let (done, said) = world.land(&[&world.made("two.txt", "2\n")]);
    assert!(done && !said.contains("wait"), "{said}");
    assert_eq!(world.on_main(), ["two.txt", "base"]);
}

#[test]
fn a_broken_checkout_of_the_check_is_made_again_and_a_full_disk_blames_nobody() {
    let world = World::new();
    let checkout = || {
        let lines = fs::read_dir(world.base.join("state/line")).unwrap();
        lines
            .map(|line| line.unwrap().path().join("checkout"))
            .next()
            .unwrap()
    };
    world.during("echo x > left.txt; mkdir -p deep; git init -q deep/er\n");
    assert!(world.land(&[&world.made("one.txt", "1\n")]).0);
    world.during("test ! -e left.txt && test ! -e deep || { echo error: dirty; exit 1; }\n");
    let lock = git(&checkout(), &["rev-parse", "--absolute-git-dir"]);
    fs::write(format!("{}/index.lock", lock.trim()), "").unwrap();
    let (done, text) = world.land(&[&world.made("two.txt", "2\n")]);
    assert!(done, "a killed Git left its lock: {text}");
    fs::remove_file(checkout().join(".git")).unwrap();
    let (done, text) = world.land(&[&world.made("three.txt", "3\n")]);
    assert!(done, "no longer a checkout: {text}");

    let four = world.made("four.txt", "4\n");
    let mut full = world.landing(&[&four]);
    full.env("LANGSPAN_STATE_FLOOR_BYTES", u64::MAX.to_string());
    let (done, text) = said(&mut full);
    assert!(!done && text.contains("the check does not start"), "{text}");
    assert_eq!(world.on_main()[0], "three.txt");
    assert!(world.land(&[&four]).0, "it was not taken out");
}

#[test]
fn what_a_check_hides_from_git_is_not_there_for_the_next_commit() {
    let world = World::new();
    let hides = |flag: &str, file: &str| {
        format!("git update-index --{flag} {file} && echo hidden > {file}\n")
    };
    let both = hides("skip-worktree", "shared.txt") + &hides("assume-unchanged", "notes0.txt");
    world.during(&both);
    assert!(world.land(&[&world.made("one.txt", "1\n")]).0);
    world.during("! grep -l hidden shared.txt notes0.txt && test -z \"$(git status --porcelain)\" || exit 1\n");
    let (done, text) = world.land(&[&world.made("two.txt", "2\n")]);
    assert!(done, "{text}");
}

#[test]
fn without_a_check_file_the_answer_names_the_check_that_was_found() {
    let world = World::new();
    world.without_settings(&[("Makefile", "test:\n\ttest ! -e bad.txt\n")]);
    let good = world.made("good.txt", "1\n");
    let (done, said) = world.land(&[&good]);
    assert!(!done && said.contains("`make test`"), "{said}");
    assert_eq!(world.on_main()[0], "project");
    let file = said.lines().find(|line| line.starts_with('{')).unwrap();
    fs::create_dir_all(world.person().join(".langspan")).unwrap();
    let check = world.made(".langspan/land.json", file);
    let (done, said) = world.land(&[&good, &check]);
    assert!(!done && said.contains("each push: make test \n"), "{said}");
    world.on();
    let (done, said) = world.land(&[&good, &check]);
    assert!(done, "{said}");
    let (done, said) = world.land(&[&world.made("bad.txt", "1\n")]);
    assert!(!done, "{said}");
    assert_eq!(world.on_main()[..2], [".langspan/land.json", "good.txt"]);
}

#[test]
fn a_push_whose_answer_was_lost_is_settled_by_what_main_holds() {
    for (hook, is_taken) in [("post-receive", true), ("pre-receive", false)] {
        let world = World::new();
        let person = world.person();
        support::write_executable(
            world.base.join("hub/hooks").join(hook),
            "#!/bin/sh\nkill -9 $PPID\n",
        );
        fs::write(person.join("a.txt"), "x\n").unwrap();
        world.commit(&person, "a.txt", "a.txt");
        let mut land = world.command(support::langspan_executable(), &person);
        let (done, text) = said(land.args(["land", "HEAD"]));
        assert_eq!(done, is_taken, "{hook}: {text}");
        let main = world.on_main();
        assert_eq!(main.contains(&"a.txt".to_owned()), is_taken, "{main:?}");
        assert!(done || text.contains("push to"), "{text}");
    }
}

#[test]
fn a_landing_names_the_files_its_check_added_to_the_checkout() {
    let world = World::new();
    let here = world.person().join("only-here.txt");
    fs::write(&here, "never committed\n").unwrap();
    let bring = format!(
        "cp '{}' . && echo built > \"$(git rev-parse --git-common-dir)/info/exclude\" && touch built && grep -q never only-here.txt\n",
        here.display()
    );
    world.during(&bring);
    let (done, said) = world.land(&[&world.made("one.txt", "1\n")]);
    assert!(done, "{said}");
    assert!(
        said.contains("1 changed or new file(s) that main does not hold: \"only-here.txt\""),
        "{said}"
    );
}

const MAIN: &str = "refs/langspan/land/origin/main";

fn original_piece(world: &World, folder: &std::path::Path) -> String {
    fs::write(folder.join("one.txt"), "one\n").unwrap();
    git(folder, &["add", "one.txt"]);
    git(folder, &["commit", "-m", "one.txt"]);
    let id = git(folder, &["rev-parse", "HEAD"]).trim().to_owned();
    let (ok, text) = world.line(folder, &["follow"]);
    assert!(ok && text.contains("is on the line"), "{text}");
    id
}

fn remake(world: &World, bad: &[String]) {
    let writer = langspan::git::line_writer::LineWriter::open(
        &world.person(),
        MAIN,
        &world.base.join("writer"),
    )
    .unwrap();
    writer.remake(bad).unwrap();
}

#[test]
fn own_verdict_names_the_remade_commit_without_another_push() {
    let world = World::new();
    world.on();
    let folder = world.folder("one");
    let original = original_piece(&world, &folder);
    world.main_gets_text("other.txt", "other\n");
    git(
        &world.person(),
        &["fetch", "origin", &format!("main:{MAIN}")],
    );
    remake(&world, &[]);
    let landed = world.is("refs/langspan/line^1");
    assert_ne!(original.trim(), landed);
    git(
        &world.person(),
        &["push", "origin", &format!("{landed}:main")],
    );
    git(&world.person(), &["update-ref", MAIN, &landed]);
    let (ok, text) = said(
        world
            .landing(&[original.trim()])
            .current_dir(&folder)
            .env("CODEX_SANDBOX", "1"),
    );
    assert!(
        ok && text.contains(&format!("is on main as {:.10}", landed)),
        "{text}"
    );
    assert_eq!(world.on_main(), ["one.txt", "other.txt", "base"]);
}

#[test]
fn own_verdict_waits_for_removal_after_the_log_is_written() {
    let world = World::new();
    world.on();
    let folder = world.folder("one");
    let id = original_piece(&world, &folder);
    let lock = fs::File::create(world.place().join("land.lock")).unwrap();
    lock.lock().unwrap();
    fs::write(world.place().join(format!("{id}.log")), "error: too deep\n").unwrap();
    let trace = world.base.join("trace");
    let mut child = world
        .landing(&[&id[..10]])
        .current_dir(&folder)
        .env("GIT_TRACE2_EVENT", &trace)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    support::wait_until("land to read the line", LIMIT, || {
        child.try_wait().unwrap().is_some()
            || fs::read_to_string(&trace).is_ok_and(|log| log.contains("refs/langspan/line"))
    });
    assert!(child.try_wait().unwrap().is_none());
    remake(&world, &[id]);
    drop(lock);
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        !output.status.success() && text.contains("error: too deep"),
        "{text}"
    );
}

#[test]
fn own_verdict_does_not_resubmit_a_refused_piece() {
    let world = World::new();
    world.on();
    let folder = world.folder("one");
    let commit = original_piece(&world, &folder);
    fs::write(
        world.place().join(format!("{commit}.log")),
        "error: too deep\n",
    )
    .unwrap();
    remake(&world, std::slice::from_ref(&commit));
    let before = world.is("refs/langspan/line");
    let (ok, text) = said(world.landing(&[&commit]).current_dir(&folder));
    assert_eq!(world.is("refs/langspan/line"), before, "{text}");
    assert!(
        !ok && text.contains("taken out")
            && text.contains("error: too deep")
            && text.contains("Full log:"),
        "{text}"
    );
    assert_eq!(world.on_main(), ["base"]);
}

#[test]
fn own_verdict_needs_a_live_lander_and_consent_and_only_blocks_once() {
    let world = World::new();
    world.on();
    let agent = world.agent_of("codex", ONE);
    let folder = world.folder("one");
    let stop = || agent.event("Stop", &world.person(), "", &serde_json::json!({}));
    assert!(stop().is_null());
    fs::write(
        world.notes(&folder).join("langspan-session"),
        format!("codex.{ONE}"),
    )
    .unwrap();
    world.piece(&folder, "one.txt");
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    let called = fs::File::options()
        .write(true)
        .open(world.place().join("waiting"))
        .unwrap();
    called.set_modified(long_ago).unwrap();
    assert!(stop().is_null());
    let lock = fs::File::create(world.place().join("land.lock")).unwrap();
    lock.lock().unwrap();
    world.never_asked();
    assert!(stop().is_null());
    world.agrees();
    for file in ["off", "asked", "stuck", "refused", "declined"] {
        let path = world.place().join(file);
        fs::write(&path, "").unwrap();
        assert!(stop().is_null(), "{file}");
        fs::remove_file(path).unwrap();
    }
    let reply = stop();
    assert_eq!(reply["decision"], "block", "{reply}");
    assert!(stop().is_null());
}

#[test]
fn own_verdict_is_awaited_while_the_check_is_about_to_start() {
    let world = World::new();
    world.on();
    let agent = world.agent_of("codex", ONE);
    let folder = world.folder("one");
    fs::write(
        world.notes(&folder).join("langspan-session"),
        format!("codex.{ONE}"),
    )
    .unwrap();
    world.piece(&folder, "one.txt");
    let reply = agent.event("Stop", &world.person(), "", &serde_json::json!({}));
    assert_eq!(reply["decision"], "block", "{reply}");
}

#[test]
fn own_verdict_that_nobody_works_on_is_not_waited_for() {
    let world = World::new();
    world.on();
    let folder = world.folder("one");
    let id = original_piece(&world, &folder);
    let _ = fs::remove_file(world.place().join("waiting"));
    let (ok, text) = said(world.landing(&[&id]).current_dir(&folder));
    assert!(ok && text.contains("is on main"), "{text}");
}

#[test]
fn own_verdict_reports_an_unheard_failure_once() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = world.folder("one");
    fs::write(
        world.notes(&folder).join("langspan-session"),
        format!("claude-code.{ONE}"),
    )
    .unwrap();
    let id = original_piece(&world, &folder);
    fs::write(
        world.place().join(format!("{id}.log")),
        "checking\nerror: wrong folder\n",
    )
    .unwrap();
    remake(&world, &[id]);
    let stop = || agent.event("Stop", &world.person(), "", &serde_json::json!({}));
    let reply = stop();
    assert_eq!(reply["decision"], "block", "{reply}");
    assert!(
        reply["reason"]
            .as_str()
            .unwrap()
            .contains("error: wrong folder")
    );
    assert!(stop().is_null());
}

#[test]
fn own_verdict_of_an_earlier_commit_is_not_lost_behind_a_later_one() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = world.folder("one");
    fs::write(
        world.notes(&folder).join("langspan-session"),
        format!("claude-code.{ONE}"),
    )
    .unwrap();
    let first = original_piece(&world, &folder);
    fs::write(folder.join("two.txt"), "two\n").unwrap();
    git(&folder, &["add", "two.txt"]);
    git(&folder, &["commit", "-m", "two.txt"]);
    assert!(world.line(&folder, &["follow"]).0);
    fs::write(world.place().join(format!("{first}.log")), "").unwrap();
    remake(&world, std::slice::from_ref(&first));
    let reply = agent.event("Stop", &world.person(), "", &serde_json::json!({}));
    let reason = reply["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains(&format!("took your commit {first:.10} out")),
        "{reply}"
    );
}

mod resolved_merge {
    use super::*;
    use std::path::Path;

    fn send(world: &World, folder: &Path, automatic: bool, names: &[&str]) -> (bool, String) {
        if automatic {
            world.line(folder, &["follow"])
        } else {
            said(world.landing(names).current_dir(folder))
        }
    }

    fn check(world: &World, folder: &Path, automatic: bool, id: &str) {
        if automatic {
            let (ok, text) = world.line(&world.person(), &["land"]);
            assert!(ok, "{text}");
            assert!(
                world
                    .on_main()
                    .iter()
                    .any(|s| s == "resolved" || s == "next"),
                "{text}"
            );
        }
        let before = world.on_main();
        let (ok, text) = send(world, folder, false, &[id]);
        assert!(ok && text.contains("is on main"), "{text}");
        assert_eq!(world.on_main(), before);
    }

    fn clash(automatic: bool, resolution: &str) {
        let world = World::new();
        let folder = world.folder("mine");
        fs::write(folder.join("shared.txt"), "mine\n").unwrap();
        fs::write(folder.join("new.txt"), "new\n").unwrap();
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-m", "mine"]);
        let a = git(&folder, &["rev-parse", "HEAD"]);
        world.main_gets_text("shared.txt", "theirs\n");
        if automatic {
            world.folder("newer");
        }
        let (ok, text) = send(&world, &folder, automatic, &["HEAD"]);
        assert!(
            !ok && text.contains("clashes") && text.contains("shared.txt"),
            "{text}"
        );
        git(&folder, &["fetch", world.address().as_str(), "main"]);
        if resolution == "mine\n" {
            git(
                &folder,
                &["merge", "-s", "ours", "-m", "resolved", "FETCH_HEAD"],
            );
        } else {
            let (ok, text) = support::try_git(&folder, &["merge", "--no-edit", "FETCH_HEAD"]);
            assert!(!ok && text.contains("shared.txt"), "{text}");
            fs::write(folder.join("shared.txt"), resolution).unwrap();
            git(&folder, &["commit", "-am", "resolved"]);
        }
        let m = git(&folder, &["rev-parse", "HEAD"]);
        let names: &[&str] = match resolution {
            "mine\n" => &["HEAD"],
            "theirs\n" => &[a.trim(), m.trim()],
            _ => &[m.trim()],
        };
        let (ok, text) = send(&world, &folder, automatic, names);
        assert!(world.has("new.txt"), "{text}");
        assert_eq!(
            git(
                &world.person(),
                &["show", "refs/langspan/line^1:shared.txt"]
            ),
            resolution,
            "{text}"
        );
        let verdict = if automatic {
            "is on the line"
        } else {
            "is on main"
        };
        assert!(
            ok && text.contains(verdict) && !text.contains("clashes"),
            "{text}"
        );
        check(&world, &folder, automatic, m.trim());
        assert_eq!(world.on_hub("shared.txt"), resolution, "{text}");
        assert_eq!(world.on_hub("new.txt"), "new\n");
        assert_eq!(world.on_main(), ["resolved", "shared.txt", "base"]);
    }

    fn clean(automatic: bool) {
        let world = World::new();
        let folder = world.folder("mine");
        fs::write(folder.join("first.txt"), "first\n").unwrap();
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-m", "first"]);
        let (ok, text) = send(&world, &folder, automatic, &["HEAD"]);
        assert!(ok, "{text}");
        if automatic {
            assert!(world.line(&world.person(), &["land"]).0);
        }
        world.main_gets_text("peer.txt", "peer\n");
        git(&folder, &["fetch", world.address().as_str(), "main"]);
        git(&folder, &["merge", "--no-ff", "-m", "sync", "FETCH_HEAD"]);
        fs::write(folder.join("next.txt"), "next\n").unwrap();
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-m", "next"]);
        let id = git(&folder, &["rev-parse", "HEAD"]);
        let (ok, text) = send(&world, &folder, automatic, &["HEAD^", "HEAD"]);
        assert!(
            ok && text.contains(if automatic {
                "is on the line"
            } else {
                "is on main"
            }),
            "{text}"
        );
        check(&world, &folder, automatic, id.trim());
        assert_eq!(world.on_main(), ["next", "peer.txt", "first", "base"]);
        assert_eq!(world.on_hub("next.txt"), "next\n");
        assert_eq!(world.on_hub("first.txt"), "first\n");
        assert_eq!(world.on_hub("peer.txt"), "peer\n");
    }

    fn foreign(automatic: bool) {
        let world = World::new();
        git(&world.person(), &["checkout", "-b", "feature"]);
        world.made("private.txt", "private\n");
        git(&world.person(), &["checkout", "main"]);
        let folder = world.folder("mine");
        git(&folder, &["merge", "--no-ff", "-m", "foreign", "feature"]);
        let (ok, text) = send(&world, &folder, automatic, &["HEAD"]);
        assert!(!world.has("private.txt"), "{text}");
        assert!(!ok && !text.contains("is on main"), "{text}");
        assert!(text.contains("you did not make it here"), "{text}");
        assert_eq!(world.on_main(), ["base"]);
    }

    #[test]
    fn merging_main_into_a_persons_branch_does_not_send_it() {
        let world = World::new();
        git(&world.person(), &["checkout", "-b", "feature"]);
        world.made("private.txt", "private\n");
        git(&world.person(), &["checkout", "main"]);
        let folder = world.folder("mine");
        git(&folder, &["checkout", "--detach", "feature"]);
        world.main_gets_text("peer.txt", "peer\n");
        git(&folder, &["fetch", &world.address(), "main"]);
        git(&folder, &["merge", "-m", "sync", "FETCH_HEAD"]);
        let (ok, text) = send(&world, &folder, false, &["HEAD"]);
        assert!(!world.has("private.txt"), "{text}");
        assert!(!ok && text.contains("you did not make it here"), "{text}");
        assert_eq!(world.on_main(), ["peer.txt", "base"]);
    }

    #[test]
    fn a_merge_in_the_persons_checkout_names_the_commits_it_would_bring_along() {
        let world = World::new();
        let person = world.person();
        let private = world.made("private.txt", "private\n");
        world.main_gets_text("peer.txt", "peer\n");
        git(&person, &["fetch", &world.address(), "main"]);
        git(&person, &["merge", "-m", "sync", "FETCH_HEAD"]);
        let (ok, text) = world.land(&["HEAD"]);
        assert!(!ok && text.contains(&private[..10]), "{text}");
        assert_eq!(world.on_main(), ["peer.txt", "base"]);
        let (ok, text) = world.land(&[&private, "HEAD"]);
        assert!(ok, "{text}");
        assert_eq!(world.on_hub("private.txt"), "private\n");
        assert_eq!(world.on_hub("peer.txt"), "peer\n");
    }

    #[test]
    fn a_later_edit_of_a_waiting_file_does_not_clash_with_it_after_a_merge() {
        let world = World::new();
        let folder = world.folder("mine");
        let makes = |text: &str, title: &str| {
            fs::write(folder.join("own.txt"), text).unwrap();
            git(&folder, &["add", "."]);
            git(&folder, &["commit", "-m", title]);
        };
        world.main_gets_text("peer.txt", "peer\n");
        world.folder("newer");
        makes("one\n", "one");
        let (ok, text) = send(&world, &folder, true, &[]);
        assert!(ok && text.contains("is on the line"), "{text}");
        makes("two\n", "two");
        git(&folder, &["fetch", &world.address(), "main"]);
        git(&folder, &["merge", "--no-ff", "-m", "sync", "FETCH_HEAD"]);
        let (ok, text) = send(&world, &folder, true, &[]);
        assert!(ok && !text.contains("clashes"), "{text}");
        assert!(world.line(&world.person(), &["land"]).0);
        assert_eq!(world.on_hub("own.txt"), "two\n");
        assert_eq!(world.on_hub("peer.txt"), "peer\n");
    }

    #[test]
    fn a_clean_merge_does_not_repeat_a_waiting_piece() {
        use langspan::git::line_writer::{Answer, LineWriter, Piece};

        let world = World::new();
        let person = world.person();
        let a = world.made("first.txt", "first\n");
        world.main_gets_text("peer.txt", "peer\n");
        world.folder("mine");
        let writer = LineWriter::open(&person, MAIN, &world.base.join("writer")).unwrap();
        let answer = writer.finish(Piece {
            commit: a,
            base: None,
            replaces: Vec::new(),
        });
        assert!(matches!(answer, Answer::Landed(_)), "{answer:?}");
        let waiting = world.is("refs/langspan/line^1");
        git(&person, &["merge", "-m", "sync", MAIN]);
        world.during("exit 1\n");
        let (ok, text) = world.land(&["HEAD"]);
        assert!(!ok && !text.contains("is on main"), "{text}");
        assert_eq!(world.is("refs/langspan/line^1"), waiting, "{text}");
        assert!(world.has("first.txt") && world.has("peer.txt"));
        assert_eq!(world.on_main(), ["peer.txt", "base"]);
    }

    #[test]
    fn named_mine() {
        clash(false, "mine\n");
    }
    #[test]
    fn named_mixture() {
        clash(false, "mixture\n");
    }
    #[test]
    fn named_theirs() {
        clash(false, "theirs\n");
    }
    #[test]
    fn named_clean() {
        clean(false);
    }
    #[test]
    fn named_foreign() {
        foreign(false);
    }
    #[test]
    fn automatic_mine() {
        clash(true, "mine\n");
    }
    #[test]
    fn automatic_mixture() {
        clash(true, "mixture\n");
    }
    #[test]
    fn automatic_theirs() {
        clash(true, "theirs\n");
    }
    #[test]
    fn automatic_clean() {
        clean(true);
    }
    #[test]
    fn automatic_foreign() {
        foreign(true);
    }
}
