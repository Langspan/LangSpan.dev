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

pub(crate) struct Landing<'a> {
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

    pub(crate) fn another_landing(&self) -> fs::File {
        let lander = self.place().join("land.lock");
        let lander = fs::File::create(lander).unwrap();
        let only_ours = fs::Permissions::from_mode(0o600);
        lander.set_permissions(only_ours).unwrap();
        lander.lock().unwrap();
        lander
    }

    pub(crate) fn lands_after_the_other(&self, commit: &str) -> Landing<'_> {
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

    pub(crate) fn ends(mut self) -> (bool, String) {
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

#[test]
fn a_commit_waits_only_while_a_start_is_at_work() {
    let world = World::new();
    let person = world.person();
    let agent = world.agent(ONE);
    fs::write(world.base.join("state/landing-agreed"), "").unwrap();
    let starting = world.own_place().join("starting");
    let start = fs::File::create(&starting).unwrap();
    let only_ours = fs::Permissions::from_mode(0o600);
    start.set_permissions(only_ours).unwrap();
    start.lock().unwrap();
    fs::write(person.join("one.txt"), "1\n").unwrap();
    let commit = "git add one.txt && git commit -m one.txt";
    let told = agent.runs(commit).unwrap_err();
    let same = agent.write(&person.join("two.txt"), "2\n").unwrap_err();
    let unnamed = ["python3 fix.py", "make format"].map(|run| agent.runs(run).expect_err(run));
    for told in [told, same].iter().chain(&unnamed) {
        assert!(told.contains("Your own folder is being made"), "{told}");
    }
    let stash = agent.runs("git stash").unwrap_err();
    assert!(stash.contains("shared with the person"), "{stash}");
    agent.runs("git status && git log -1").unwrap();
    assert_eq!(fs::read_to_string(person.join("one.txt")).unwrap(), "1\n");
    drop(start);
    assert!(starting.exists());
    agent.commits(&person, "one.txt");
    assert_eq!(
        git(&person, &["log", "-1", "--format=%s"]).trim(),
        "one.txt"
    );
}

impl World {
    fn on_while(&self, meanwhile: impl FnOnce()) -> (bool, String) {
        let program = self.base.join("slow-upload-pack");
        let waits = "#!/bin/sh\ntouch \"$HOME/fetches\"\nwhile [ ! -e \"$HOME/goes-on\" ]; do sleep 0.05; done\nexec git-upload-pack \"$@\"\n";
        support::write_executable(&program, waits);
        let person = self.person();
        let program = program.to_str().unwrap();
        git(&person, &["config", "remote.origin.uploadpack", program]);
        std::thread::scope(|scope| {
            let on = scope.spawn(|| self.line(&person, &["on"]));
            let fetches = self.base.join("fetches");
            support::wait_until("the fetch", LIMIT, || fetches.exists());
            meanwhile();
            fs::write(self.base.join("goes-on"), "").unwrap();
            on.join().unwrap()
        })
    }
}

#[test]
fn off_said_while_it_is_being_switched_on_is_the_last_word() {
    for was_off in [false, true] {
        let world = World::after_setup();
        let person = world.person();
        if was_off {
            assert!(world.line(&person, &["off"]).0);
        }
        let mut told = String::new();
        let (on, text) = world.on_while(|| told = world.line(&person, &["off"]).1);
        assert!(told.contains("just being switched on"), "{told}");
        assert!(!on && text.contains("switched off meanwhile"), "{text}");
        let place = world.place();
        assert!(!world.is_on() && place.join("off").exists());
        let left = ["starting", "off-before"].map(|left| place.join(left).exists());
        assert_eq!(left, [false; 2]);
        let commit = world.made("one.txt", "1\n");
        world.session_starts();
        assert!(!world.is_on() && !world.has("one.txt"), "{commit}");
        assert_eq!(world.on_main(), ["base"]);
    }
}

#[test]
fn on_said_after_off_is_the_last_word() {
    let world = World::after_setup();
    let person = world.person();
    let (off, told) = world.line(&person, &["off"]);
    assert!(off && !told.contains("just being switched on"), "{told}");
    let (on, text) = world.on_while(|| ());
    assert!(on && world.is_on(), "{text}");
    let place = world.place();
    let left = ["off", "off-before", "starting"].map(|left| place.join(left).exists());
    assert_eq!(left, [false; 3]);
}

#[test]
fn the_line_starts_though_a_git_left_behind_still_works_on_it() {
    let world = World::after_setup();
    let place = world.own_place();
    fs::create_dir_all(place.join("writer")).unwrap();
    let left_behind = fs::File::create(place.join("writer/turn")).unwrap();
    left_behind.lock().unwrap();
    let trace = world.base.join("trace");
    let mut start = world.command(support::langspan_executable(), &world.person());
    start.args(["line", "start"]).env("GIT_TRACE", &trace);
    let start = Owned::spawn(&mut start);
    support::wait_until("the start to try again or to give up", LIMIT, || {
        let trace = fs::read_to_string(&trace).unwrap_or_default();
        let fetches = trace.matches("built-in: git fetch").count();
        fetches > 1 || place.join("not-on").exists()
    });
    let why = fs::read_to_string(place.join("not-on"));
    assert!(why.is_err(), "{why:?}");
    let (landed, told) = world.land(&[&world.made("one.txt", "1\n")]);
    assert!(!landed && told.contains("ends by itself"), "{told}");
    drop(left_behind);
    world.goes_on_after(start);
}

#[test]
fn an_uninstall_while_it_is_being_switched_on_leaves_nothing_on() {
    for purge in [false, true] {
        let world = World::after_setup();
        drop(world.coordinator());
        let person = world.person();
        let settings = person.join(".git/config");
        let mut gone = (false, String::new());
        let mut before = String::new();
        let (on, text) = world.on_while(|| {
            before = fs::read_to_string(&settings).unwrap();
            gone = world.uninstall(purge);
        });
        assert!(gone.0, "{}", gone.1);
        assert!(!on && text.contains("not set up on this machine"), "{text}");
        assert!(!person.join(".git/hooks/post-commit").exists());
        assert_eq!(fs::read_to_string(&settings).unwrap(), before);
        let state = world.base.join("state");
        assert!(!state.join("landing-agreed").exists());
        assert!(!world.own_place().join("on").exists());
        assert!(!state.join("folders").exists());
        assert!(!purge || !state.exists(), "it came back after the purge");
    }
}
