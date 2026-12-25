#![cfg(unix)]

use super::line_by_itself::{Agent, LIMIT, number};
use super::own_folders::{World, said};
use crate::support::{self, git};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::Duration,
};

const LINE: &str = "refs/langspan/line";

impl World {
    pub(crate) fn mark(&self) -> PathBuf {
        self.place().join("waiting")
    }

    pub(crate) fn lander(&self) -> std::process::Command {
        let mut lander = self.command(support::langspan_executable(), &self.person());
        lander.args(["line", "land", "waiting"]);
        lander
    }

    pub(crate) fn holds_the_check(&self) {
        let holds = support::until_there("$HOME/go");
        self.during(&format!("touch \"$HOME/at\"; {holds}"));
    }

    pub(crate) fn lands_while_the_check_holds(&self) -> Child {
        self.holds_the_check();
        let lander = self.lander().stdout(Stdio::null()).spawn().unwrap();
        support::wait_until("the check to run", LIMIT, || self.base.join("at").exists());
        lander
    }

    fn main_is_broken(&self) {
        self.during("echo run >> \"$HOME/runs\"\n[ -e repaired.txt ] || { echo 'error: broken'; exit 1; }\n");
    }

    fn runs(&self) -> usize {
        let runs = fs::read_to_string(self.base.join("runs")).unwrap_or_default();
        runs.lines().count()
    }

    fn rested_after(&self, runs: usize) {
        support::wait_until("the lander to rest", LIMIT, || !self.mark().exists());
        assert_eq!(self.runs(), runs, "{}", self.lander_said());
    }

    fn ended_after(&self, runs: usize) {
        self.rested_after(runs);
        let lander = self.last_lander().unwrap();
        support::wait_until("the lander to end", LIMIT, || !support::alive(lander));
        assert_eq!(self.runs(), runs, "{}", self.lander_said());
    }

    fn rests_after(&self, runs: usize) {
        self.rested_after(runs);
        let before = self.last_lander().unwrap();
        support::wait_until("the next lander to look and end", LIMIT, || {
            let next = self.last_lander().filter(|next| *next != before);
            next.is_some_and(|next| !support::alive(next))
        });
        assert_eq!(self.runs(), runs, "{}", self.lander_said());
    }

    fn last_lander(&self) -> Option<i32> {
        let lander = fs::read_to_string(self.place().join("land.lock"));
        lander.ok()?.parse().ok()
    }

    fn main_is_repaired(&self) {
        self.main_gets("repaired.txt");
    }

    fn main_gets(&self, file: &str) {
        self.main_gets_text(file, "x\n");
    }

    pub(crate) fn main_gets_text(&self, file: &str, text: &str) {
        let elsewhere = self.base.join("elsewhere");
        if !elsewhere.exists() {
            git(&self.base, &["clone", "-q", "hub", "elsewhere"]);
        }
        fs::write(elsewhere.join(file), text).unwrap();
        git(&elsewhere, &["add", file]);
        git(&elsewhere, &["commit", "-q", "-m", file]);
        git(&elsewhere, &["push", "-q", "origin", "main"]);
    }

    pub(crate) fn is(&self, name: &str) -> String {
        git(&self.person(), &["rev-parse", name]).trim().to_owned()
    }
}

fn waits_for_the_turn(lander: &mut Child) {
    support::holds_for("the lander waits", Duration::from_millis(300), || {
        lander.try_wait().unwrap().is_none()
    });
}

#[test]
fn a_held_check_nobody_noted_ends_with_the_folder_of_its_test() {
    let world = World::new();
    world.piece(&world.folder("one"), "a.txt");
    let holds = support::until_there("$HOME/go");
    world.during(&format!("echo $$ > \"$HOME/check\"; {holds}"));
    let mut lander = world.lander().stdout(Stdio::null()).spawn().unwrap();
    let check = number(&world.base.join("check"));
    lander.kill().unwrap();
    lander.wait().unwrap();
    let _ = fs::remove_file(world.place().join("check.process"));
    drop(world);
    support::process_gone(check);
}

#[test]
fn a_piece_that_comes_while_the_lander_checks_lands_too() {
    let world = World::new();
    let folder = world.folder("one");
    world.piece(&folder, "a.txt");
    let mut lander = world.lands_while_the_check_holds();
    world.piece(&folder, "b.txt");
    world.check_goes_on();
    assert!(lander.wait().unwrap().success());
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
    assert!(!world.mark().exists());
}

#[test]
fn a_piece_that_comes_after_the_last_look_lands_though_its_lander_is_killed() {
    let world = World::new();
    let folder = world.folder("one");
    world.piece(&folder, "a.txt");
    let with_a = world.is(LINE);
    world.piece(&folder, "b.txt");
    let with_b = world.is(LINE);
    git(&world.person(), &["update-ref", LINE, &with_a]);
    let a = world.is("refs/langspan/line^1");
    let mut lander = world.lands_while_the_check_holds();

    let turn = fs::File::open(world.place().join("lock")).unwrap();
    turn.lock().unwrap();
    world.check_goes_on();
    support::wait_until("the first piece to land", LIMIT, || {
        world.is("refs/langspan/land/origin/main") == a
    });
    waits_for_the_turn(&mut lander);
    git(&world.person(), &["update-ref", LINE, &with_b]);
    fs::write(world.mark(), "").unwrap();
    world.during("echo $PPID > \"$HOME/lander\"; sleep 300\n");
    drop(turn);

    let second = number(&world.base.join("lander"));
    world.during("");
    let (killed, text) = said(
        world
            .command("kill", &world.base)
            .args(["-9", &second.to_string()]),
    );
    assert!(killed, "{text}");
    lander.wait().unwrap();
    assert!(world.mark().exists(), "nobody would start the next lander");
    assert!(world.lander().status().unwrap().success());
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
    assert!(!world.mark().exists());
}

#[test]
fn a_lander_that_may_not_land_looks_once() {
    let world = World::new();
    let folder = world.folder("one");
    world.piece(&folder, "a.txt");
    world.never_asked();
    let trace = world.base.join("trace");
    let (ended, text) = said(world.lander().env("GIT_TRACE", &trace));
    assert!(ended && text.contains("has not agreed yet"), "{text}");
    let trace = fs::read_to_string(trace).unwrap();
    assert_eq!(trace.matches("built-in: git fetch").count(), 1, "{trace}");
    assert_eq!(text.matches("has not agreed yet").count(), 1, "{text}");
    assert!(!world.mark().exists());
}

fn piece(agent: &Agent, folder: &Path, file: &str) -> String {
    agent.write(&folder.join(file), "x\n").unwrap();
    let said = agent.commits(folder, file);
    assert!(said.contains("is on the line."), "{said}");
    said
}

#[test]
fn an_author_hears_of_each_different_reason_why_main_is_broken() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let folder = agent.sent_away();
    world.during("echo 'error: one'; exit 1\n");
    let mut told = piece(&agent, &folder, "a.txt");
    for error in ["error: one", "error: two"] {
        world.during(&format!("echo '{error}'; exit 1\n"));
        world.main_gets(&format!("{}.txt", &error[7..]));
        support::wait_for(error, LIMIT, || {
            told += &agent.next_call(&folder);
            let heard = told.contains(error).then_some(());
            heard.ok_or_else(|| told.clone() + &world.lander_said())
        });
    }
}

#[test]
fn a_broken_main_is_checked_again_only_when_something_changed() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let two = world.agent("0b0b0b0b-2222-4222-8222-000000000002");
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    let hears = |agent: &Agent, folder: &Path, mut told: String| {
        support::wait_until("the author to hear", LIMIT, || {
            told += &agent.next_call(folder);
            told.contains("main itself fails its check.")
        });
        assert!(told.contains("not at fault"), "{told}");
        assert!(!told.contains("line back"), "{told}");
    };
    world.main_is_broken();
    let said = piece(&one, &mine, "a.txt");
    world.rests_after(4);
    hears(&one, &mine, said);

    let said = piece(&two, &theirs, "b.txt");
    world.rests_after(8);
    hears(&two, &theirs, said);
    let again = one.next_call(&mine);
    assert!(!again.contains("main itself"), "told twice: {again}");

    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(!landed && world.runs() > 8, "nobody looked: {text}");
    let asked = world.runs();
    world.rests_after(asked);

    world.main_is_repaired();
    world.lands("the pieces that waited", "b.txt");
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "repaired.txt", "base"]);
    assert_eq!(world.runs(), asked + 1, "{}", world.lander_said());
}

#[test]
fn the_coordinator_may_end_while_main_is_broken_and_the_next_one_looks_once() {
    let world = World::new();
    world.on();
    world.main_is_broken();
    world.piece(&world.folder("one"), "a.txt");
    world.ends_after("the check to fail", |_| world.runs() >= 4);
    world.ended_after(4);
    world.ends_after("the next one to look", |_| !world.mark().exists());
    world.ended_after(4);
    world.main_is_repaired();
    let _daemon = world.coordinator();
    world.lands("the piece that waited", "a.txt");
    assert_eq!(world.runs(), 5, "{}", world.lander_said());
}

#[test]
fn a_check_without_a_result_is_tried_twice() {
    let world = World::new();
    world.on();
    world.during("echo run >> \"$HOME/runs\"; kill -9 $$\n");
    world.piece(&world.folder("one"), "a.txt");
    world.ends_after("the check to be tried", |_| world.runs() >= 4);
    world.ended_after(4);
    let said = world.lander_said();
    assert!(said.contains("gave no result: it was killed"), "{said}");
    assert!(world.has("a.txt"), "{said}");
    world.during("");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed, "{text}");
    assert_eq!(world.on_main(), ["a.txt", "base"]);

    let world = World::new();
    world.on();
    world.during("kill -9 $$\n");
    world.piece(&world.folder("one"), "a.txt");
    world.piece(&world.folder("two"), "b.txt");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(!landed && text.contains("no result"), "{text}");
    assert!(world.has("a.txt") && world.has("b.txt"), "{text}");
    world.during("");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed, "{text}");
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
}

#[test]
fn a_setting_the_person_changes_counts_from_the_next_round_on() {
    let world = World::new();
    let folder = world.folder("one");
    world.piece(&folder, "a.txt");
    let (bin, log) = (world.base.join("bin"), world.base.join("ssh.log"));
    fs::create_dir(&bin).unwrap();
    let ssh = "#!/bin/sh\necho \"$*\" >> \"$HOME/ssh.log\"\nfor last; do :; done\neval \"$last\"\n";
    support::write_executable(bin.join("ssh"), ssh);
    let there = format!("ssh://hub.invalid{}", world.base.join("hub").display());
    let person = world.person();
    git(&person, &["config", "remote.origin.url", &there]);
    git(&person, &["config", "core.sshCommand", "ssh -v"]);
    support::person_agreed(&world.place(), &there, "main", json!(["sh", "check.sh"]));

    world.holds_the_check();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut lander = world.lander();
    let mut lander = lander.env("PATH", path).spawn().unwrap();
    support::wait_until("the check to run", LIMIT, || world.base.join("at").exists());
    git(&person, &["config", "--unset", "core.sshCommand"]);
    world.piece(&folder, "b.txt");
    world.check_goes_on();
    assert!(lander.wait().unwrap().success());
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
    let log = fs::read_to_string(log).unwrap();
    let never_asks: Vec<_> = log
        .lines()
        .map(|one| one.contains("BatchMode=yes"))
        .collect();
    assert_eq!(never_asks, [false, true, true], "{log}");
}

#[test]
fn what_another_one_fetched_meanwhile_is_main_and_no_piece() {
    let world = World::new();
    world.piece(&world.folder("one"), "a.txt");
    world.main_gets("first.txt");
    let turn = fs::File::open(world.place().join("lock")).unwrap();
    turn.lock().unwrap();
    let mut lander = world.lander();
    let mut lander = lander.stdout(Stdio::piped()).spawn().unwrap();
    let seen = "refs/langspan/land/origin/main";
    let subject = || git(&world.person(), &["log", "-1", "--format=%s", seen]);
    support::wait_until("the lander to fetch", LIMIT, || {
        subject().trim() == "first.txt"
    });
    waits_for_the_turn(&mut lander);
    world.main_gets("second.txt");
    let fetch = format!("+refs/heads/main:{seen}");
    git(&world.person(), &["fetch", "-q", "origin", &fetch]);
    drop(turn);
    let ended = lander.wait_with_output().unwrap();
    let text = String::from_utf8(ended.stdout).unwrap();
    assert!(text.contains("1 piece(s) checked"), "{text}");
    assert_eq!(
        world.on_main(),
        ["a.txt", "second.txt", "first.txt", "base"]
    );
}

#[test]
fn a_landing_asks_git_as_often_for_five_pieces_as_for_one() {
    let world = World::new();
    let folder = world.folder("one");
    let (bin, calls) = (world.base.join("bin"), world.base.join("calls"));
    fs::create_dir(&bin).unwrap();
    let git = "#!/bin/sh\necho \"$*\" >> \"$HOME/calls\"\nPATH=${PATH#*:} exec git \"$@\"\n";
    support::write_executable(bin.join("git"), git);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut asked = Vec::new();
    for pieces in [1, 1, 5] {
        for nth in 0..pieces {
            world.piece(&folder, &format!("{}-{nth}.txt", asked.len()));
        }
        let _ = fs::remove_file(&calls);
        let (landed, text) = said(world.lander().env("PATH", &path));
        let all = format!("{pieces} piece(s) checked");
        assert!(landed && text.contains(&all), "{text}");
        asked.push(fs::read_to_string(&calls).unwrap());
    }
    let is_counted = |call: &&str| !call.ends_with("--git-common-dir");
    let count = |calls: &String| calls.lines().filter(is_counted).count();
    let counts: Vec<_> = asked.iter().map(count).collect();
    assert_eq!(counts[1..], [25, 25], "{}", asked[1]);
}

#[test]
fn to_follow_a_commit_and_to_move_the_folder_start_git_only_so_often() {
    let world = World::new();
    let folder = world.folder("one");
    world.piece(&folder, "first.txt");
    let trace = world.base.join("trace");
    for file in ["second.txt", "third.txt"] {
        fs::write(folder.join(file), "x\n").unwrap();
        git(&folder, &["add", file]);
        git(&folder, &["commit", "-qm", file]);
        for (form, count) in [(&["follow", "unseen"][..], 24), (&["settle"], 6)] {
            fs::create_dir(&trace).unwrap();
            let mut line = world.command(support::langspan_executable(), &folder);
            let line = line.env("GIT_TRACE2_EVENT", &trace);
            let (done, text) = said(line.arg("line").args(form));
            assert!(done, "{text}");
            let processes = fs::read_dir(&trace).unwrap().flatten();
            let started = processes.map(|one| {
                let events = fs::read_to_string(one.path()).unwrap();
                let is_start = |line: &&str| line.contains(r#""event":"start""#);
                events.lines().find(is_start).unwrap_or_default().to_owned()
            });
            let mut started: Vec<_> = started.collect();
            started.sort();
            assert_eq!(started.len(), count, "{form:?} {}", started.join("\n"));
            fs::remove_dir_all(&trace).unwrap();
        }
        assert!(world.has(file));
    }
}

#[test]
fn what_waits_for_a_file_ends_with_the_folder() {
    let world = World::new();
    let folder = world.base.join("waits");
    fs::create_dir(&folder).unwrap();
    let waits = support::until_there(folder.join("go").to_str().unwrap());
    let mut waits = support::Owned::spawn(world.command("sh", &world.base).args(["-c", &waits]));
    support::holds_for("the wait", Duration::from_millis(300), || {
        waits.child().try_wait().unwrap().is_none()
    });
    fs::remove_dir(folder).unwrap();
    support::wait_until("the wait to end", LIMIT, || {
        waits.child().try_wait().unwrap().is_some()
    });
}

const BY_FLAGS: &str = r#"echo run >> "$HOME/runs"
if [ -e "$HOME/pause" ] && [ "$(grep -c run "$HOME/runs")" = 2 ]; then
  touch "$HOME/at"; HOLDS
fi
if [ -e "$HOME/machine" ]; then echo 'error: machine'; exit 1; fi
if [ -e "$HOME/broken" ] && [ ! -e repaired.txt ]; then echo 'error: broken'; exit 1; fi
if ls bad-*.txt; then echo 'error: bad'; exit 1; fi
"#;
const MOVED: &str = "main moves";

impl World {
    pub(super) fn is_as_at_the_start(&self) {
        let start = self.base.join("start");
        let entries = fs::read_dir(&self.base)
            .unwrap()
            .map(|one| one.unwrap().path());
        let entries = entries.filter(|path| path != &start);
        let mut copy = self.command("cp", &self.base);
        copy.arg(if cfg!(target_os = "macos") {
            "-cRp"
        } else {
            "-a"
        });
        if start.exists() {
            let (removed, text) = said(self.command("rm", &self.base).arg("-rf").args(entries));
            assert!(removed, "{text}");
            copy.args(["start/.", "."]);
        } else {
            fs::create_dir(&start).unwrap();
            copy.args(entries).arg(&start);
        }
        let (copied, text) = said(&mut copy);
        assert!(copied, "{text}");
    }
}

fn run_row(main: &str, columns: &[&[&str]]) -> Vec<(Vec<String>, usize)> {
    let world = World::new();
    let folder = world.folder("one");
    let flag = |name: &str| fs::write(world.base.join(name), "").unwrap();
    let lands = || {
        let (ended, text) = said(&mut world.lander());
        assert!(ended && !world.mark().exists(), "{text}");
    };
    world.during(&BY_FLAGS.replace("HOLDS", &support::until_there("$HOME/go")));
    world.piece(&folder, "a.txt");
    match main {
        "good" => {}
        "fails once" => ["broken", "pause"].map(flag).into_iter().collect(),
        "fails twice" => {
            flag("broken");
            lands();
        }
        _ => {
            flag("machine");
            lands();
            fs::remove_file(world.base.join("machine")).unwrap();
        }
    }
    let cell = |comes: &&[&str]| {
        world.is_as_at_the_start();
        let lander = (main == "fails once").then(|| {
            let lander = world.lander().stdout(Stdio::null()).spawn().unwrap();
            support::wait_until("main to fail", LIMIT, || world.base.join("at").exists());
            lander
        });
        for one in *comes {
            match *one {
                MOVED => world.main_is_repaired(),
                file => world.piece(&folder, file),
            }
        }
        if let Some(mut lander) = lander {
            world.check_goes_on();
            assert!(lander.wait().unwrap().success());
        }
        lands();
        (world.on_main(), world.runs())
    };
    columns.iter().map(cell).collect()
}

type Row<'a> = [(&'a [&'a str], usize); 5];

fn meets(main: &str, row: Row) {
    let repair = ["repaired.txt", "bad-b.txt"];
    let comes = [&[][..], &["b.txt"], &["bad-b.txt"], &repair, &[MOVED]];
    let met = run_row(main, &comes);
    let on: Vec<_> = (row.iter())
        .map(|(on, runs)| (on.iter().map(|one| (*one).to_owned()).collect(), *runs))
        .collect();
    assert_eq!(met, on, "{main}, {comes:?}");
}

const A: [&str; 2] = ["a.txt", "base"];
const B: [&str; 3] = ["b.txt", "a.txt", "base"];
const NONE: [&str; 1] = ["base"];
const R: [&str; 3] = ["repaired.txt", "a.txt", "base"];
const AFTER_IT: [&str; 3] = ["a.txt", "repaired.txt", "base"];

#[test]
fn what_comes_meets_a_good_main() {
    meets("good", [(&A, 1), (&B, 1), (&A, 3), (&R, 4), (&AFTER_IT, 1)]);
}

#[test]
fn what_comes_meets_a_main_that_fails_once() {
    let row: Row = [(&NONE, 4), (&NONE, 7), (&NONE, 7), (&R, 9), (&AFTER_IT, 3)];
    meets("fails once", row);
}

#[test]
fn what_comes_meets_a_main_that_fails_twice() {
    let row: Row = [(&NONE, 4), (&NONE, 8), (&NONE, 8), (&R, 10), (&AFTER_IT, 5)];
    meets("fails twice", row);
}

#[test]
fn what_comes_meets_a_main_that_the_machine_failed() {
    let row: Row = [(&NONE, 4), (&B, 5), (&A, 10), (&R, 10), (&AFTER_IT, 5)];
    meets("failed by the machine", row);
}
