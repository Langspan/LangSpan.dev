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

    fn landing(&self, commits: &[&str]) -> Command {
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

    fn is_checked(&self, commit: &str) -> Child {
        let _ = fs::remove_file(self.base.join("at"));
        self.during("touch \"$HOME/at\"; while [ ! -f \"$HOME/go\" ]; do sleep 0.1; done\n");
        let mut landing = self.landing(&[commit]);
        let landing = landing.stdout(Stdio::null()).stderr(Stdio::null());
        let landing = landing.spawn().unwrap();
        support::wait_until("the check to run", LIMIT, || self.base.join("at").exists());
        landing
    }

    fn check_goes_on(&self) {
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
    let other = world.base.join("other");
    git(&world.base, &["clone", "-q", "hub", "other"]);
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
fn a_shallow_clone_is_refused_before_anything_is_fetched() {
    let world = World::new();
    world.made("a.txt", "x\n");
    git(&world.person(), &["push", "-q", "origin", "main"]);
    let hub = format!("file://{}", world.base.join("hub").display());
    let shallow = world.base.join("shallow");
    git(&world.base, &["clone", "-q", "--depth=1", &hub, "shallow"]);
    let mut land = world.command(support::langspan_executable(), &shallow);
    let (done, text) = said(land.args(["land", "HEAD"]));
    assert!(!done && text.contains("this clone is shallow"), "{text}");
    let refs = git(&shallow, &["for-each-ref", "refs/langspan"]);
    assert_eq!(refs, "");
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
