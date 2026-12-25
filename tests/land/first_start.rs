#![cfg(unix)]

use crate::{
    consent::ASKS,
    line_by_itself::LIMIT,
    own_folders::World,
    support::{self, Owned, git},
};
use serde_json::json;
use std::{
    fs,
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";

struct Landing<'a> {
    world: &'a World,
    name: String,
    run: Owned,
}

impl World {
    fn after_setup() -> Self {
        let world = Self::new();
        fs::write(world.base.join("state/landing-agreed"), "").unwrap();
        world
    }

    fn another_landing(&self) -> fs::File {
        let lander = self.place().join("land.lock");
        let lander = fs::File::create(lander).unwrap();
        let only_ours = fs::Permissions::from_mode(0o600);
        lander.set_permissions(only_ours).unwrap();
        lander.lock().unwrap();
        lander
    }

    fn lands_after_the_other(&self, commit: &str) -> Landing<'_> {
        let name = format!("landing-{commit}");
        let said = fs::File::create(self.base.join(&name)).unwrap();
        let mut command = self.landing(&[commit]);
        command.stdout(said.try_clone().unwrap()).stderr(said);
        let landing = Landing {
            world: self,
            name,
            run: Owned::spawn(&mut command),
        };
        support::wait_until("the landing to wait", LIMIT, || {
            landing.said().contains("this one waits for it")
        });
        landing
    }

    fn session_starts(&self) {
        let person = self.person();
        let agent = self.agent(ONE);
        agent.event("SessionStart", &person, "", &json!({}));
    }

    fn line_goes_on(&self) {
        let place = self.place();
        support::wait_until("the line to start or to give up", LIMIT, || {
            self.is_on() || place.join("not-on").exists()
        });
        let why = fs::read_to_string(place.join("not-on"));
        assert!(self.is_on(), "{why:?}");
    }
}

impl Landing<'_> {
    fn said(&self) -> String {
        fs::read_to_string(self.world.base.join(&self.name)).unwrap()
    }

    fn ends(mut self) -> (bool, String) {
        let mut ended = None;
        support::wait_until("the landing to end", LIMIT, || {
            ended = self.run.child().try_wait().unwrap();
            ended.is_some()
        });
        (ended.unwrap().success(), self.said())
    }
}

#[test]
fn commits_land_though_the_line_starts_meanwhile() {
    let world = World::after_setup();
    let commits = [world.made("one.txt", "1\n"), world.made("two.txt", "2\n")];
    let other = world.another_landing();
    let landings = commits
        .each_ref()
        .map(|one| world.lands_after_the_other(one));
    world.session_starts();
    world.line_goes_on();
    drop(other);
    for landing in landings {
        let (landed, said) = landing.ends();
        assert!(landed && said.contains("is on main"), "{said}");
    }
    let mut main = world.on_main();
    main.sort();
    assert_eq!(main, ["base", "one.txt", "two.txt"]);
    assert!(world.is_on());
}

#[test]
fn a_line_that_starts_meanwhile_brings_no_yes_along() {
    let world = World::after_setup();
    world.during("touch \"$HOME/ran\"\n");
    let commit = world.made("one.txt", "1\n");
    let other = world.another_landing();
    let landing = world.lands_after_the_other(&commit);
    world.session_starts();
    world.line_goes_on();
    world.never_asked();
    drop(other);
    let (landed, said) = landing.ends();
    assert!(!landed && said.contains(ASKS), "{said}");
    assert!(!world.has("one.txt"), "on the line without a yes: {said}");
    assert!(!world.base.join("ran").exists(), "{said}");
    assert_eq!(world.on_main(), ["base"]);
}

#[test]
fn a_line_that_goes_off_meanwhile_lands_nothing_until_it_is_said_again() {
    let world = World::new();
    world.on();
    let commit = world.made("one.txt", "1\n");
    let other = world.another_landing();
    let landing = world.lands_after_the_other(&commit);
    assert!(world.line(&world.person(), &["off"]).0);
    drop(other);
    let (landed, said) = landing.ends();
    assert!(!landed && said.contains("switched off meanwhile"), "{said}");
    assert_eq!(world.on_main(), ["base"]);
    let (landed, said) = world.land(&[&commit]);
    assert!(landed, "{said}");
    world.on();
    let (landed, said) = world.line(&world.person(), &["land"]);
    assert!(landed, "{said}");
    assert_eq!(world.on_main(), ["one.txt", "base"]);
}

impl World {
    fn start_that_met_a_landing(&self) -> Owned {
        let trace = self.base.join("trace");
        let mut start = self.command(support::langspan_executable(), &self.person());
        start.args(["line", "start"]).env("GIT_TRACE", &trace);
        let start = Owned::spawn(&mut start);
        support::wait_until("the start to meet the landing", LIMIT, || {
            fs::read_to_string(&trace).is_ok_and(|trace| trace.contains("refs/langspan/line-aside"))
        });
        start
    }

    fn goes_on_after(&self, start: Owned) {
        assert!(start.wait_with_output().status.success());
        self.line_goes_on();
        assert!(!self.place().join("not-on").exists());
    }
}

#[test]
fn the_line_starts_once_the_landing_before_it_is_done() {
    let world = World::after_setup();
    let mut landing = world.is_checked(&world.made("one.txt", "1\n"));
    let start = world.start_that_met_a_landing();
    world.check_goes_on();
    assert!(landing.wait().unwrap().success());
    world.goes_on_after(start);
    assert!(world.agent(ONE).sent_away().join("one.txt").exists());
}

#[test]
fn the_line_starts_though_the_landing_before_it_was_killed() {
    let world = World::after_setup();
    let mut landing = world.is_checked(&world.made("one.txt", "1\n"));
    let start = world.start_that_met_a_landing();
    landing.kill().unwrap();
    landing.wait().unwrap();
    world.goes_on_after(start);
    assert_eq!(world.on_main(), ["base"]);
}

impl World {
    fn start_that_met_no_answer(&self) -> (Owned, PathBuf) {
        let remote = TcpListener::bind("127.0.0.1:0").unwrap();
        let settings = self.base.join("settings-of-the-start");
        let away = format!(
            "[include]\npath = {}\n[url \"http://{}/\"]\ninsteadOf = ../\n",
            support::GIT_SETTINGS,
            remote.local_addr().unwrap()
        );
        fs::write(&settings, away).unwrap();
        let mut start = self.command(support::langspan_executable(), &self.person());
        start.args(["line", "start"]);
        let start = Owned::spawn(start.env("GIT_CONFIG_GLOBAL", &settings));
        remote.accept().unwrap();
        (start, settings)
    }

    fn remote_answers_again(settings: &Path) {
        let settings_of_all = format!("[include]\npath = {}\n", support::GIT_SETTINGS);
        fs::write(settings, settings_of_all).unwrap();
    }
}

#[test]
fn the_reason_is_told_at_the_first_write_and_the_line_starts_once_the_remote_answers() {
    let world = World::after_setup();
    let person = world.person();
    let address = git(&person, &["remote", "get-url", "origin"]);
    let remote = TcpListener::bind("127.0.0.1:0").unwrap();
    let hangs_up = format!("http://{}/hub", remote.local_addr().unwrap());
    git(&person, &["remote", "set-url", "origin", &hangs_up]);
    let agent = world.agent(ONE);
    remote.accept().unwrap();
    drop(remote);
    let not_on = world.place().join("not-on");
    support::wait_until("the reason", LIMIT, || not_on.exists());
    let mine = person.join("mine.txt");
    let told = agent.write(&mine, "1\n").unwrap_err();
    let parts = ["tries again by itself", "could not fetch"];
    assert!(parts.iter().all(|part| told.contains(part)), "{told}");
    agent.write(&mine, "1\n").unwrap();
    git(&person, &["remote", "set-url", "origin", address.trim()]);
    support::wait_until("the line to start", LIMIT, || world.is_on());
    assert!(!not_on.exists());
}

#[test]
fn a_line_switched_off_stays_off_though_its_start_goes_on() {
    let world = World::after_setup();
    let (start, settings) = world.start_that_met_no_answer();
    assert!(world.line(&world.person(), &["off"]).0);
    World::remote_answers_again(&settings);
    assert!(start.wait_with_output().status.success());
    assert!(!world.is_on() && !world.place().join("not-on").exists());
}

#[test]
fn a_start_that_goes_on_keeps_what_the_person_chose_meanwhile() {
    let world = World::after_setup();
    world.key("");
    let (start, settings) = world.start_that_met_no_answer();
    let (on, text) = world.line(&world.person(), &["on", "unsigned"]);
    assert!(on && text.contains("not signed, as you asked"), "{text}");
    World::remote_answers_again(&settings);
    assert!(start.wait_with_output().status.success());
    assert!(world.is_on() && world.place().join("unsigned").exists());
}

#[test]
fn the_new_commit_hook_is_started_once_before_any_commit_and_does_nothing() {
    let world = World::after_setup();
    let person = world.person();
    let bin = world.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let git_that_notes =
        "#!/bin/sh\necho \"$*\" >> \"$HOME/calls\"\nPATH=${PATH#*:} exec git \"$@\"\n";
    support::write_executable(bin.join("git"), git_that_notes);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let commit = world.made("one.txt", "1\n");
    let mut start = world.command(support::langspan_executable(), &person);
    let started = start.args(["line", "start"]).env("PATH", path).status();
    assert!(started.unwrap().success() && world.is_on());
    support::wait_until("the new hook to run", LIMIT, || {
        let calls = fs::read_to_string(world.base.join("calls")).unwrap();
        calls.contains("rev-parse -q --verify refs/worktree/langspan/base")
    });
    let hook = person.join(".git/hooks/post-commit");
    support::wait_until("the new hook to end", LIMIT, || {
        let all = Command::new("ps").args(["-axo", "command="]).output();
        !String::from_utf8_lossy(&all.unwrap().stdout).contains(hook.to_str().unwrap())
    });
    assert_eq!(git(&person, &["rev-parse", "HEAD"]).trim(), commit);
    assert!(
        !world.has("one.txt"),
        "a commit of the person is on the line"
    );
    assert_eq!(world.on_main(), ["base"]);
}

#[test]
fn a_commit_hook_of_the_person_runs_only_at_their_commit() {
    let world = World::after_setup();
    let theirs = world.person().join(".git/hooks/post-commit");
    let counts = "#!/bin/sh\necho run >> \"$HOME/runs-of-theirs\"\n";
    support::write_executable(&theirs, counts);
    let before = fs::read(&theirs).unwrap();
    let (started, text) = world.line(&world.person(), &["start"]);
    assert!(started && world.is_on(), "{text}");
    world.made("one.txt", "1\n");
    let runs = fs::read_to_string(world.base.join("runs-of-theirs")).unwrap();
    assert_eq!(runs, "run\n");
    assert_eq!(fs::read(theirs).unwrap(), before);
}

#[test]
#[cfg(target_os = "macos")]
fn the_line_starts_though_its_commit_hook_cannot_be_started() {
    let world = World::after_setup();
    let hooks = world.person().join(".git/hooks");
    let nothing_new_runs = "everyone deny execute,file_inherit,only_inherit";
    let mut chmod = world.command("chmod", &world.base);
    let denied = chmod.args(["+a", nothing_new_runs]).arg(&hooks).status();
    assert!(denied.unwrap().success());
    let (started, text) = world.line(&world.person(), &["start"]);
    assert!(started && world.is_on(), "{text}");
    let started = Command::new(hooks.join("post-commit")).status();
    assert_eq!(
        started.unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
}
