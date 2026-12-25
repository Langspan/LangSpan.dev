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

pub(crate) const HOLDS: &str =
    "touch \"$HOME/at\"; while [ -d \"$HOME\" ] && [ ! -f \"$HOME/go\" ]; do sleep 0.1; done\n";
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
        self.during(HOLDS);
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

    fn rests_after(&self, runs: usize) {
        support::wait_until("the lander to rest", LIMIT, || !self.mark().exists());
        assert_eq!(self.runs(), runs, "{}", self.lander_said());
        support::holds_for("no other check", Duration::from_secs(2), || {
            self.runs() == runs
        });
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
    world.during(&format!("echo $$ > \"$HOME/check\"; {HOLDS}"));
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
    world.rests_after(4);
    world.ends_after("the next one to look", |_| !world.mark().exists());
    world.rests_after(4);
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
    world.rests_after(4);
    world.during("");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed, "{text}");
    assert_eq!(world.on_main(), ["a.txt", "base"]);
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

    world.during(HOLDS);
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
fn nothing_lands_from_a_clone_without_its_history() {
    let world = World::new();
    world.piece(&world.folder("one"), "a.txt");
    let base = world.is("main") + "\n";
    fs::write(world.person().join(".git/shallow"), base).unwrap();
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(!landed && text.contains("this clone is shallow"), "{text}");
    assert_eq!(world.on_main(), ["base"]);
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
    assert_eq!(counts[1..], [27, 27], "{}", asked[1]);
}

const BY_FLAGS: &str = r#"echo run >> "$HOME/runs"
if [ -e "$HOME/pause" ] && [ "$(grep -c run "$HOME/runs")" = 2 ]; then
  touch "$HOME/at"; while [ -d "$HOME" ] && [ ! -f "$HOME/go" ]; do sleep 0.1; done
fi
if [ -e "$HOME/machine" ]; then echo 'error: machine'; exit 1; fi
if [ -e "$HOME/broken" ] && [ ! -e repaired.txt ]; then echo 'error: broken'; exit 1; fi
if ls bad-*.txt; then echo 'error: bad'; exit 1; fi
"#;
const MOVED: &str = "main moves";

impl World {
    fn is_as_at_the_start(&self) {
        let start = self.base.join("start");
        let copies = if cfg!(target_os = "macos") {
            "cp -cRp"
        } else {
            "cp -a"
        };
        let all = "find . -mindepth 1 -maxdepth 1 ! -name start -exec";
        let script = if start.exists() {
            format!("{all} rm -rf {{}} + && {copies} start/. .")
        } else {
            format!("mkdir start && {all} {copies} {{}} start/ \\;")
        };
        let (copied, text) = said(self.command("sh", &self.base).args(["-c", &script]));
        assert!(copied, "{text}");
    }
}

fn row(main: &str, columns: &[&[&str]]) -> Vec<(Vec<String>, usize)> {
    let world = World::new();
    let folder = world.folder("one");
    let flag = |name: &str| fs::write(world.base.join(name), "").unwrap();
    let lands = || {
        let (ended, text) = said(&mut world.lander());
        assert!(ended && !world.mark().exists(), "{text}");
    };
    world.during(BY_FLAGS);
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

#[test]
fn what_comes_meets_every_state_of_main_as_the_table_of_adr_0054_says() {
    let (good, bad) = (["b.txt"], ["bad-b.txt"]);
    let repair = ["repaired.txt", "bad-b.txt"];
    let comes = [&[][..], &good, &bad, &repair, &[MOVED]];
    let (a, b) = (["a.txt", "base"], ["b.txt", "a.txt", "base"]);
    let (none, r) = (["base"], ["repaired.txt", "a.txt", "base"]);
    let moved = ["a.txt", "repaired.txt", "base"];
    let table = [
        (
            "good",
            [(&a[..], 1), (&b, 1), (&a, 3), (&r, 4), (&moved, 1)],
        ),
        (
            "fails once",
            [(&none, 4), (&none, 7), (&none, 7), (&r, 9), (&moved, 3)],
        ),
        (
            "fails twice",
            [(&none, 4), (&none, 8), (&none, 8), (&r, 10), (&moved, 5)],
        ),
        (
            "failed by the machine",
            [(&none, 4), (&b, 5), (&a, 10), (&r, 10), (&moved, 5)],
        ),
    ];
    let wrong_in = |(main, expected): (&str, [(&[&str], usize); 5])| {
        let mut wrong = String::new();
        for ((comes, is), (on, runs)) in comes.iter().zip(row(main, &comes)).zip(expected) {
            if (is.0.iter().map(|one| &**one).collect::<Vec<_>>(), is.1) != (on.to_vec(), runs) {
                wrong += &format!("{main}, {comes:?}: {is:?} and not {on:?} {runs}\n");
            }
        }
        wrong
    };
    let wrong = std::thread::scope(|scope| {
        let rows = table.map(|one| scope.spawn(move || wrong_in(one)));
        rows.map(|one| one.join().unwrap()).concat()
    });
    assert_eq!(wrong, "");
}
