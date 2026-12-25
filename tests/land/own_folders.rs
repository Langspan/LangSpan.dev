#![cfg(unix)]

use crate::support;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        Barrier,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Instant,
};
use support::git;

const AGENTS: usize = 5;
const PIECES: usize = 4;
const GATE: &str = r#"["sh","check.sh"]"#;

pub(crate) struct World {
    pub(crate) base: PathBuf,
    pub(crate) path: std::ffi::OsString,
}

impl World {
    pub(crate) fn end_landers(&self) {
        let lines = fs::read_dir(self.base.join("state/line"));
        for line in lines.into_iter().flatten().flatten() {
            let Ok(mut lock) = fs::File::open(line.path().join("land.lock")) else {
                continue;
            };
            let mut lander = String::new();
            let is_noted = std::io::Read::read_to_string(&mut lock, &mut lander).is_ok();
            if !is_noted || lander.is_empty() || lock.try_lock().is_ok() {
                continue;
            }
            let check = fs::read(line.path().join("check.process")).unwrap_or_default();
            let check = serde_json::from_slice::<serde_json::Value>(&check).unwrap_or_default();
            let check = check["pid"].to_string();
            let parent = Command::new("ps")
                .args(["-o", "ppid=", "-p", &check])
                .output();
            let is_its_own =
                parent.is_ok_and(|ps| String::from_utf8_lossy(&ps.stdout).trim() == lander);
            let _ = Command::new("kill").args(["-9", &lander]).output();
            if is_its_own {
                let group = format!("-{check}");
                let _ = Command::new("kill").args(["-9", "--", &group]).output();
            }
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.end_landers();
        let a_lander_may_still_write = 100;
        for _ in 0..a_lander_may_still_write {
            if fs::remove_dir_all(&self.base).is_ok() || !self.base.exists() {
                return;
            }
        }
    }
}

impl World {
    fn is_made_in(base: &Path) {
        let person = base.join("person");
        git(base, &["init", "-q", "--bare", "-b", "main", "hub"]);
        git(base, &["init", "-q", "-b", "main", "person"]);
        git(&person, &["remote", "add", "origin", "../hub"]);
        developer(&person);
        fs::create_dir(person.join(".langspan")).unwrap();
        let config = format!(r#"{{"version":1,"onto":"main","gate":{GATE},"timeout_s":60}}"#);
        fs::write(person.join(".langspan/land.json"), config).unwrap();
        let check = "[ ! -f \"$HOME/during\" ] || . \"$HOME/during\"\nif grep -rn BROKEN --include='*.txt' .; then echo 'error: broken'; exit 1; fi\n";
        fs::write(person.join("check.sh"), check).unwrap();
        fs::write(person.join("shared.txt"), "one\ntwo\nthree\n").unwrap();
        for agent in 0..AGENTS {
            fs::write(person.join(format!("notes{agent}.txt")), "a\nb\nc\n").unwrap();
        }
        git(&person, &["add", "."]);
        git(&person, &["commit", "-q", "-m", "base"]);
        git(&person, &["push", "-q", "origin", "main"]);
    }

    pub(crate) fn new() -> Self {
        let base = support::scratch_dir("ls-own-folders");
        support::private_dir(&base.join("state"));
        fs::copy(support::GIT_SETTINGS, base.join("gitconfig")).unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let world = Self { base, path };
        let recipe = include_str!("own_folders.rs");
        support::copy_of_folder("world", recipe, &world.base, Self::is_made_in);
        let person = world.person();
        git(&person, &["update-index", "-q", "--refresh"]);
        support::write_executable(
            person.join(".git/hooks/pre-commit"),
            "#!/bin/sh\necho ran >> \"$(dirname \"$0\")/../project-hook\"\n",
        );
        world.agrees_to_check(serde_json::from_str(GATE).unwrap());
        world
    }

    pub(crate) fn cloned(&self, from: &str, name: &str) -> PathBuf {
        git(&self.base, &["clone", "-q", from, name]);
        let clone = self.base.join(name);
        developer(&clone);
        clone
    }

    pub(crate) fn own_place(&self) -> PathBuf {
        support::line_place(&self.base.join("state"), &self.person())
    }

    pub(crate) fn address(&self) -> String {
        let hub = fs::canonicalize(self.base.join("hub")).unwrap();
        hub.to_str().unwrap().to_owned()
    }

    pub(crate) fn agrees(&self) {
        let ask = ["show", "main:.langspan/land.json"];
        let policy = git(&self.base.join("hub"), &ask);
        let policy: serde_json::Value = serde_json::from_str(&policy).unwrap();
        self.agrees_to_check(policy["gate"].clone());
    }

    fn agrees_to_check(&self, gate: serde_json::Value) {
        support::person_agreed(&self.own_place(), &self.address(), "main", gate);
    }

    pub(crate) fn never_asked(&self) {
        fs::remove_file(self.own_place().join("agreed")).unwrap();
    }

    pub(crate) fn person(&self) -> PathBuf {
        self.base.join("person")
    }

    pub(crate) fn command(&self, program: impl AsRef<std::ffi::OsStr>, at: &Path) -> Command {
        let mut command = Command::new(program);
        support::no_real_host(&mut command)
            .current_dir(at)
            .env("HOME", &self.base)
            .env("PATH", &self.path)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("LANGSPAN_STATE_DIR", self.base.join("state"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_STATE_FLOOR_BYTES", "0")
            .env("GIT_CONFIG_GLOBAL", self.base.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", at.file_name().unwrap());
        command
    }

    pub(crate) fn line(&self, at: &Path, words: &[&str]) -> (bool, String) {
        let mut command = self.command(support::langspan_executable(), at);
        let command = command.arg("line").args(words);
        match words {
            ["on" | "off", ..] => told(support::terminal::person(command)),
            _ => said(command),
        }
    }

    pub(crate) fn place_for(&self, name: &str) -> PathBuf {
        self.base.join("state/folders/made").join(name)
    }

    pub(crate) fn notes(&self, folder: &Path) -> PathBuf {
        let all = folder.parent().unwrap().file_name().unwrap();
        let notes = self.base.join("state/folder-git").join(all);
        notes.join(folder.file_name().unwrap())
    }

    pub(crate) fn folder(&self, name: &str) -> PathBuf {
        let path = self.place_for(name);
        let (made, text) = self.line(&self.person(), &["folder", path.to_str().unwrap()]);
        assert!(made, "{text}");
        for line in fs::read_dir(self.base.join("state/line")).unwrap() {
            let line = line.unwrap().path();
            if !line.join("lands").exists() {
                fs::write(line.join("on"), self.person().to_str().unwrap()).unwrap();
            }
        }
        path
    }

    pub(crate) fn commit(&self, at: &Path, file: &str, message: &str) -> String {
        git(at, &["add", file]);
        self.commits(at, &["-m", message])
    }

    pub(crate) fn commits(&self, at: &Path, how: &[&str]) -> String {
        let mut command = self.command("git", at);
        let (made, text) = said(command.arg("commit").args(how));
        assert!(made, "{text}");
        text + &self.line(at, &["follow"]).1
    }

    pub(crate) fn on_main(&self) -> Vec<String> {
        let subjects = git(&self.base.join("hub"), &["log", "--format=%s", "main"]);
        subjects.lines().map(str::to_owned).collect()
    }
}

pub(crate) fn developer(at: &Path) {
    git(at, &["config", "user.name", "Dev"]);
    git(at, &["config", "user.email", "dev@example.invalid"]);
}

pub(crate) fn said(command: &mut Command) -> (bool, String) {
    told(command.output().unwrap())
}

fn told(ran: Output) -> (bool, String) {
    let text = [ran.stdout, ran.stderr].concat();
    (ran.status.success(), String::from_utf8(text).unwrap())
}

fn work(world: &World, agent: usize, both_wrote: &Barrier) -> Vec<String> {
    let folder = world.folder(&format!("agent{agent}"));
    let notes = folder.join(format!("notes{agent}.txt"));
    fs::write(&notes, format!("a\nunfinished {agent}\nc\n")).unwrap();
    let mut texts = Vec::new();
    for nth in 0..PIECES {
        let subject = format!("piece {agent}.{nth}");
        let mut file = format!("work{agent}-{nth}.txt");
        let mut text = format!("{subject}\n");
        if (agent, nth) == (2, 1) {
            text += "BROKEN\n";
        } else if nth == 2 && agent >= 3 {
            file = "shared.txt".into();
            text = format!("one\n{subject}\nthree\n");
        }
        fs::write(folder.join(&file), text).unwrap();
        if file == "shared.txt" {
            both_wrote.wait();
        }
        let mut said = world.commit(&folder, &file, &subject);
        if said.contains("clashes") {
            assert!(said.contains("shared.txt"), "{said}");
            let commit = git(&folder, &["rev-parse", "HEAD"]);
            let status = ["status", "--porcelain=v2", "--branch"];
            let before = (git(&folder, &status), fs::read(&notes).unwrap());
            let (back, text) = world.line(&folder, &["back", commit.trim()]);
            let first = format!("commit what is unfinished here first (notes{agent}.txt)");
            assert!(!back && text.contains(&first), "{text}");
            assert_eq!((git(&folder, &status), fs::read(&notes).unwrap()), before);
            git(&folder, &["checkout", "-q", "--", "."]);
            let (back, text) = world.line(&folder, &["back", commit.trim()]);
            assert!(back, "{text}");
            fs::write(&notes, before.1).unwrap();
            let both = fs::read_to_string(folder.join(&file)).unwrap();
            assert!(both.contains("<<<<<<<"), "{both}");
            let mine = ["<<<<<<<", "=======", ">>>>>>>"];
            let kept = |line: &&str| !mine.iter().any(|mark| line.starts_with(mark));
            let kept: Vec<_> = both.lines().filter(kept).collect();
            fs::write(folder.join(&file), kept.join("\n") + "\n").unwrap();
            texts.push(said);
            said = world.commit(&folder, &file, &subject);
        }
        assert!(said.contains("is on the line."), "{said}");
        texts.push(said);
    }
    texts
}

pub(crate) fn held(at: &Path) -> String {
    let ask = ["status", "--porcelain=v2", "--branch"];
    git(at, &ask) + &git(at, &["diff", "HEAD"])
}

#[test]
fn what_agents_commit_in_folders_of_their_own_reaches_main_once_and_checked() {
    let world = World::new();
    let person = world.person();
    fs::write(person.join("shared.txt"), "the person's own\n").unwrap();
    let before = held(&person);
    let started = Instant::now();
    let (done, both_wrote) = (AtomicBool::new(false), Barrier::new(2));
    let land = || {
        let (landed, text) = world.line(&person, &["land"]);
        assert!(landed, "{text}");
        text
    };
    let (texts, landed) = thread::scope(|scope| {
        let lander = scope.spawn(|| {
            let mut all = String::new();
            while !done.load(Ordering::Relaxed) {
                all += &land();
            }
            all + &land()
        });
        let agents = (0..AGENTS).map(|agent| {
            scope.spawn({
                let (world, both_wrote) = (&world, &both_wrote);
                move || work(world, agent, both_wrote)
            })
        });
        let agents: Vec<_> = agents.collect();
        let texts: Vec<_> = agents.into_iter().map(|one| one.join()).collect();
        done.store(true, Ordering::Relaxed);
        (texts, lander.join().unwrap())
    });
    let texts: Vec<String> = texts.into_iter().flat_map(Result::unwrap).collect();
    let took = started.elapsed();
    let clashed = texts.iter().filter(|text| text.contains("clashes"));
    assert_eq!(clashed.count(), 1, "{texts:#?}");

    let all =
        (0..AGENTS).flat_map(|agent| (0..PIECES).map(move |nth| format!("piece {agent}.{nth}")));
    let mut good: BTreeSet<_> = all.collect();
    good.remove("piece 2.1");
    let mut main = world.on_main();
    assert_eq!(main.pop().as_deref(), Some("base"));
    assert_eq!(main.len(), good.len(), "{main:?}");
    assert_eq!(main.into_iter().collect::<BTreeSet<_>>(), good);
    git(&world.base, &["clone", "-q", "hub", "fresh"]);
    let (passes, text) = said(
        Command::new("sh")
            .arg("check.sh")
            .current_dir(world.base.join("fresh")),
    );
    assert!(passes, "{text}");
    assert!(
        landed.contains("piece 2.1") && landed.contains("error: broken"),
        "{landed}"
    );

    for agent in 0..AGENTS {
        let folder = world.place_for(&format!("agent{agent}"));
        let (moved, text) = world.line(&folder, &["follow"]);
        assert!(moved, "{text}");
        let notes = format!("notes{agent}.txt");
        let left = fs::read_to_string(folder.join(&notes)).unwrap();
        assert_eq!(left, format!("a\nunfinished {agent}\nc\n"));
        let status = git(&folder, &["status", "--porcelain"]);
        assert_eq!(status, format!(" M {notes}\n"));
    }
    let hooks = fs::read_to_string(person.join(".git/project-hook")).unwrap();
    assert_eq!(hooks.lines().count(), AGENTS * PIECES + 1);
    assert_eq!(held(&person), before);

    let folder = world.place_for("agent2");
    git(&folder, &["checkout", "-q", "--", "."]);
    let bad = ["log", "-g", "-1", "--format=%H", "--grep=^piece 2.1$"];
    let bad = git(&folder, &bad);
    let (back, text) = world.line(&folder, &["back", bad.trim()]);
    assert!(back, "{text}");
    fs::write(folder.join("work2-1.txt"), "repaired\n").unwrap();
    world.commit(&folder, "work2-1.txt", "piece 2.1 repaired");
    land();
    let main = world.on_main();
    assert_eq!(main.first().map(String::as_str), Some("piece 2.1 repaired"));
    let hour = good.len() as f64 / took.as_secs_f64() * 3600.0;
    eprintln!("{} pieces in {took:.1?}: {hour:.0} an hour", good.len());
}

#[test]
fn a_folder_that_cannot_move_stays_and_a_moved_main_is_checked_again() {
    let world = World::new();
    let (one, two) = (world.folder("one"), world.folder("two"));
    let shared = |at: &Path, text: &str| fs::write(at.join("shared.txt"), text).unwrap();
    shared(&two, "one\ntwo of two\nthree\n");
    shared(&one, "one\ntwo of one\nthree\n");
    world.commit(&one, "shared.txt", "one's piece");

    let before = held(&two);
    let (moved, text) = world.line(&two, &["follow"]);
    assert!(
        moved && text.contains("you have open: shared.txt"),
        "{text}"
    );
    assert_eq!(held(&two), before);

    fs::write(two.join("own.txt"), "first\n").unwrap();
    let text = world.commit(&two, "own.txt", "two's piece");
    assert!(
        text.contains("is on the line.") && text.contains("main has moved on"),
        "{text}"
    );
    fs::write(two.join("own.txt"), "first\nsecond\n").unwrap();
    let text = world.commit(&two, "own.txt", "two's second piece");
    assert!(text.contains("is on the line."), "{text}");

    shared(&two, "one\ntwo\nthree\n");
    git(&two, &["add", "."]);
    fs::write(two.join("notes2.txt"), "staged\n").unwrap();
    git(&two, &["add", "notes2.txt"]);
    let before = held(&two);
    let (moved, text) = world.line(&two, &["follow"]);
    assert!(moved && text.contains("main has moved on"), "{text}");
    assert_eq!(held(&two), before);
    git(&two, &["reset", "-q", "--hard"]);
    let (moved, text) = world.line(&two, &["follow"]);
    assert!(moved && text.contains("now stands on"), "{text}");
    let shown = fs::read_to_string(two.join("shared.txt")).unwrap();
    assert_eq!(shown, "one\ntwo of one\nthree\n");

    let person = world.person();
    fs::write(person.join("strange.txt"), "a stranger's\n").unwrap();
    git(&person, &["add", "strange.txt"]);
    git(
        &person,
        &["commit", "-q", "--no-verify", "-m", "a stranger's"],
    );
    let during = "rm \"$HOME/during\"; git -C \"$HOME/person\" push -q origin main\n";
    fs::write(world.base.join("during"), during).unwrap();
    let (landed, text) = world.line(&person, &["land"]);
    assert!(
        landed && text.contains("main moved during the check"),
        "{text}"
    );
    let main = [
        "two's second piece",
        "two's piece",
        "one's piece",
        "a stranger's",
        "base",
    ];
    assert_eq!(world.on_main(), main);
}

impl World {
    pub(crate) fn has(&self, file: &str) -> bool {
        let at = format!("refs/langspan/line^1:{file}");
        support::try_git(&self.person(), &["cat-file", "-e", &at]).0
    }

    pub(crate) fn piece(&self, at: &Path, file: &str) {
        fs::write(at.join(file), format!("{file}\n")).unwrap();
        let text = self.commit(at, file, file);
        let the_coordinator_was_quicker = || self.has(file);
        assert!(
            text.contains("is on the line.") || the_coordinator_was_quicker(),
            "{text}"
        );
    }

    pub(crate) fn during(&self, script: &str) {
        fs::write(self.base.join("during"), script).unwrap();
    }

    fn watch(&self) -> Watch {
        let log = self.base.join("watch.log");
        let out = fs::File::create(&log).unwrap();
        let mut command = self.command(support::langspan_executable(), &self.person());
        let command = command.args(["line", "land", "watch"]);
        let child = command.stderr(out.try_clone().unwrap()).stdout(out).spawn();
        Watch {
            child: child.unwrap(),
            log,
        }
    }
}

struct Watch {
    child: std::process::Child,
    log: PathBuf,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Watch {
    fn until(&mut self, what: &str, done: impl Fn(&str) -> bool) {
        let limit = std::time::Duration::from_secs(30);
        support::wait_until(what, limit, || {
            let log = fs::read_to_string(&self.log).unwrap();
            let ended = self.child.try_wait().unwrap();
            assert!(ended.is_none(), "the lander ended: {log}");
            done(&log)
        });
    }
}

#[test]
fn a_commit_on_an_older_start_takes_no_piece_off_the_line() {
    let world = World::new();
    let (one, two) = (world.folder("one"), world.folder("two"));
    world.piece(&two, "own.txt");
    world.piece(&one, "peer.txt");
    assert!(world.line(&two, &["follow"]).0);
    git(&two, &["reset", "-q", "--hard", "origin/main"]);
    world.piece(&two, "new.txt");
    for file in ["own.txt", "peer.txt", "new.txt"] {
        assert!(world.has(file), "{file}");
        assert!(two.join(file).exists(), "{file}");
    }

    fs::write(two.join("own.txt"), "amended\n").unwrap();
    git(&two, &["add", "own.txt"]);
    let text = world.commits(&two, &["-q", "--amend", "--no-edit"]);
    assert!(text.contains("is on the line."), "{text}");
    git(&two, &["reset", "-q", "--soft", "HEAD~1"]);
    git(&two, &["rm", "-q", "--cached", "own.txt"]);
    let text = world.commits(&two, &["-m", "without own.txt"]);
    assert!(text.contains("is on the line."), "{text}");
    assert!(world.has("peer.txt") && world.has("new.txt"));

    fs::write(one.join("peer.txt"), "peer.txt\nmore\n").unwrap();
    assert!(world.line(&one, &["follow"]).0);
    world.commit(&one, "peer.txt", "more of the peer");
    assert!(world.line(&two, &["follow"]).0);
    world.piece(&two, "first.txt");
    fs::write(two.join("peer.txt"), "peer.txt\nmore\nand more\n").unwrap();
    world.commit(&two, "peer.txt", "clashes without the peer");
    let line = git(&world.person(), &["rev-parse", "refs/langspan/line"]);
    let mut rebase = world.command("git", &two);
    let ask = ["rebase", "--onto", "origin/main", "HEAD~2"];
    let (whole, text) = said(rebase.args(ask));
    assert!(!whole, "{text}");
    assert_eq!(
        git(&world.person(), &["rev-parse", "refs/langspan/line"]),
        line,
        "{text}"
    );
    git(&two, &["rebase", "--abort"]);
    let (moved, text) = world.line(&two, &["follow"]);
    assert!(moved, "{text}");
    assert_eq!(
        git(&world.person(), &["rev-parse", "refs/langspan/line"]),
        line
    );
}

#[test]
fn a_watching_lander_outlives_a_remote_that_is_gone_for_a_while() {
    let world = World::new();
    let folder = world.folder("one");
    let (hub, away) = (world.base.join("hub"), world.base.join("away"));
    let mut watch = world.watch();
    world.piece(&folder, "a.txt");
    watch.until("the first piece lands", |log| log.contains("on main"));
    fs::rename(&hub, &away).unwrap();
    watch.until("the error is said", |log| log.contains("could not fetch"));
    world.piece(&folder, "b.txt");
    watch.until("it tries again", |log| log.contains("could not fetch"));
    fs::rename(&away, &hub).unwrap();
    watch.until("the second piece lands", |log| {
        log.matches("on main").count() == 2
    });
    let log = fs::read_to_string(&watch.log).unwrap();
    assert_eq!(log.matches("could not fetch").count(), 1, "{log}");
}

#[test]
fn new_files_of_a_piece_that_came_back_go_with_commit_all() {
    let world = World::new();
    let (one, two) = (world.folder("one"), world.folder("two"));
    world.piece(&one, "same.txt");
    fs::write(two.join("same.txt"), "of two\n").unwrap();
    fs::write(two.join("new.txt"), "new\n").unwrap();
    git(&two, &["add", "."]);
    let text = world.commits(&two, &["-m", "two files"]);
    assert!(text.contains("clashes"), "{text}");
    for round in ["first", "second"] {
        let head = git(&two, &["rev-parse", "HEAD"]);
        let (back, text) = world.line(&two, &["back", head.trim()]);
        assert!(back, "{text}");
        assert!(world.line(&two, &["follow"]).0);
        fs::write(two.join("same.txt"), format!("{round}\n")).unwrap();
        if round == "first" {
            fs::write(one.join("same.txt"), "of one again\n").unwrap();
            world.commit(&one, "same.txt", "one again");
        }
        let text = world.commits(&two, &["-am", round]);
        if round == "second" {
            assert!(text.contains("is on the line."), "{text}");
        }
    }
    assert!(world.has("new.txt"));
}

#[test]
fn a_piece_comes_back_by_the_commit_that_its_folder_shows() {
    let world = World::new();
    let folder = world.folder("one");
    fs::write(folder.join("bad.txt"), "BROKEN\n").unwrap();
    world.commit(&folder, "bad.txt", "bad");
    let own = git(&folder, &["rev-parse", "HEAD"]);
    world.main_gets_text("newer.txt", "x\n");
    let mut lander = world.lands_while_the_check_holds();
    let (whole, text) = world.line(&folder, &["follow"]);
    assert!(whole, "{text}");
    let shown = git(&folder, &["log", "-1", "--format=%H", "--grep=^bad$"]);
    assert_ne!(shown, own, "the line made it anew on the newer main");
    world.check_goes_on();
    lander.wait().unwrap();
    assert!(!world.has("bad.txt"));
    let (back, text) = world.line(&folder, &["back", shown.trim()]);
    assert!(back, "{text}");
    let status = git(&folder, &["status", "--porcelain"]);
    assert_eq!(status, " A bad.txt\n");
}

#[test]
fn a_move_killed_at_any_step_is_finished_by_the_next_one() {
    let world = World::new();
    let one = world.folder("one");
    world.piece(&one, "gone.txt");
    fs::write(one.join("long.txt"), "1\n2\n3\n4\n5\n").unwrap();
    world.commit(&one, "long.txt", "long");
    let steps = ["locked", "planned", "broken", "files", "index", "head"];
    let folders = steps.map(|step| world.folder(step));
    git(&one, &["rm", "-q", "gone.txt"]);
    fs::write(one.join("long.txt"), "1\n2\n3\n4\npeer\n").unwrap();
    world.commit(&one, "long.txt", "longer");
    world.piece(&one, "new.txt");

    for (step, folder) in steps.iter().zip(&folders) {
        fs::write(folder.join("untracked.txt"), "mine\n").unwrap();
        let mut follow = world.command(support::langspan_executable(), folder);
        let at = if *step == "broken" { "planned" } else { step };
        follow.env("LANGSPAN_TEST_MOVE_KILLED", at);
        let (whole, text) = said(follow.args(["line", "follow"]));
        assert!(!whole, "{step}: {text}");
        if *step == "broken" {
            fs::remove_file(folder.join("gone.txt")).unwrap();
            fs::write(folder.join("long.txt"), "").unwrap();
        }

        let (whole, text) = world.line(folder, &["follow"]);
        assert!(whole, "{step}: {text}");
        let long = fs::read_to_string(folder.join("long.txt")).unwrap();
        assert_eq!(long, "1\n2\n3\n4\npeer\n", "{step}");
        let status = git(folder, &["status", "--porcelain"]);
        assert_eq!(status.trim_end(), "?? untracked.txt", "{step}");
        assert_eq!(
            git(folder, &["rev-parse", "HEAD"]),
            git(&world.person(), &["rev-parse", "refs/langspan/line^1"]),
            "{step}"
        );
    }
    fs::write(folders[5].join("long.txt"), "mine\n2\n3\n4\npeer\n").unwrap();
    let text = world.commit(&folders[5], "long.txt", "mine");
    assert!(text.contains("is on the line."), "{text}");
    assert!(world.has("new.txt") && !world.has("gone.txt"));
}

#[test]
fn a_commit_that_only_gets_a_new_name_on_the_line_leaves_the_files_and_what_is_staged() {
    let world = World::new();
    let folder = world.folder("one");
    fs::write(folder.join("shared.txt"), "one\nstaged\nthree\n").unwrap();
    git(&folder, &["add", "shared.txt"]);
    fs::write(folder.join("shared.txt"), "one\nstaged\nunfinished\n").unwrap();
    let ask = ["status", "--porcelain=v2"];
    let before = (git(&folder, &ask), git(&folder, &["diff", "--cached"]));
    for (nth, step) in ["", "noted"].iter().enumerate() {
        let file = format!("{nth}.txt");
        fs::write(folder.join(&file), "x\n").unwrap();
        git(&folder, &["add", "--intent-to-add", &file]);
        git(&folder, &["commit", "-q", "-m", &file, "--", &file]);
        let mut follow = world.command(support::langspan_executable(), &folder);
        follow.env("LANGSPAN_TEST_MOVE_KILLED", step);
        let (followed, text) = said(follow.args(["line", "follow"]));
        assert_eq!(followed, step.is_empty(), "{text}");
        let (followed, text) = world.line(&folder, &["follow"]);
        assert!(followed && !text.contains("stays as it is"), "{text}");
        let after = (git(&folder, &ask), git(&folder, &["diff", "--cached"]));
        assert_eq!(after, before);
        assert_eq!(
            git(&folder, &["rev-parse", "HEAD"]),
            git(&world.person(), &["rev-parse", "refs/langspan/line^1"])
        );
    }
}
