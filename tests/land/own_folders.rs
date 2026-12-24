#![cfg(unix)]
//! The new landing from end to end, with real Git and the real program: each
//! agent commits in a folder of its own, and what passes the check is on main.

use crate::support;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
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
        let base = support::scratch_dir("ls-own-folders");
        support::private_dir(&base.join("state"));
        let world = Self { base };
        let person = world.person();
        git(&world.base, &["init", "-q", "--bare", "-b", "main", "hub"]);
        git(&world.base, &["init", "-q", "-b", "main", "person"]);
        git(&person, &["remote", "add", "origin", "../hub"]);
        git(&person, &["config", "user.name", "Dev"]);
        git(&person, &["config", "user.email", "dev@example.invalid"]);
        fs::create_dir(person.join(".langspan")).unwrap();
        let config = r#"{"version":1,"onto":"main","gate":["sh","check.sh"],"timeout_s":60}"#;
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
        support::write_executable(
            person.join(".git/hooks/pre-commit"),
            "#!/bin/sh\necho ran >> \"$(git rev-parse --git-common-dir)/project-hook\"\n",
        );
        world
    }

    fn person(&self) -> PathBuf {
        self.base.join("person")
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>, at: &Path) -> Command {
        let mut command = Command::new(program);
        support::no_real_host(&mut command)
            .current_dir(at)
            .env("HOME", &self.base)
            .env("LANGSPAN_STATE_DIR", self.base.join("state"))
            .env("LANGSPAN_STATE_FLOOR_BYTES", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", at.file_name().unwrap());
        command
    }

    fn line(&self, at: &Path, words: &[&str]) -> (bool, String) {
        let mut command = self.command(support::langspan_executable(), at);
        said(command.arg("line").args(words))
    }

    fn folder(&self, name: &str) -> PathBuf {
        let path = self.base.join(name);
        let (made, text) = self.line(&self.person(), &["folder", path.to_str().unwrap()]);
        assert!(made, "{text}");
        path
    }

    /// A plain `git commit` of one file; what it printed.
    fn commit(&self, at: &Path, file: &str, message: &str) -> String {
        git(at, &["add", file]);
        let mut command = self.command("git", at);
        let (made, text) = said(command.args(["commit", "-m", message]));
        assert!(made, "{text}");
        text
    }

    fn on_main(&self) -> Vec<String> {
        let subjects = git(&self.base.join("hub"), &["log", "--format=%s", "main"]);
        subjects.lines().map(str::to_owned).collect()
    }
}

fn said(command: &mut Command) -> (bool, String) {
    let ran = command.output().unwrap();
    let text = [ran.stdout, ran.stderr].concat();
    (ran.status.success(), String::from_utf8(text).unwrap())
}

/// The work of one agent; the texts its commits printed.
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
            let (back, text) = world.line(&folder, &["back", commit.trim()]);
            assert!(back, "{text}");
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

/// What a folder holds, unfinished work included.
fn held(at: &Path) -> String {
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
    assert!(landed.contains("piece 2.1"), "{landed}");

    for agent in 0..AGENTS {
        let folder = world.base.join(format!("agent{agent}"));
        let (moved, text) = world.line(&folder, &["follow"]);
        assert!(moved, "{text}");
        let told = text.contains("piece 2.1") && text.contains("error: broken");
        assert_eq!(told, agent == 2, "{text}");
        let notes = format!("notes{agent}.txt");
        let left = fs::read_to_string(folder.join(&notes)).unwrap();
        assert_eq!(left, format!("a\nunfinished {agent}\nc\n"));
        let status = git(&folder, &["status", "--porcelain"]);
        assert_eq!(status, format!(" M {notes}\n"));
    }
    let hooks = fs::read_to_string(person.join(".git/project-hook")).unwrap();
    assert_eq!(hooks.lines().count(), AGENTS * PIECES + 1);
    assert_eq!(held(&person), before);

    let folder = world.base.join("agent2");
    let (_, text) = world.line(&folder, &["follow"]);
    let bad = text.split("langspan line back ").nth(1).unwrap();
    let bad = bad.split('`').next().unwrap();
    let (back, text) = world.line(&folder, &["back", bad]);
    assert!(back, "{text}");
    fs::write(folder.join("work2-1.txt"), "repaired\n").unwrap();
    world.commit(&folder, "work2-1.txt", "piece 2.1 repaired");
    land();
    let main = world.on_main();
    assert_eq!(main.first().map(String::as_str), Some("piece 2.1 repaired"));
    let (_, text) = world.line(&folder, &["follow"]);
    assert!(!text.contains("taken out"), "{text}");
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
    assert!(!moved && text.contains("shared.txt"), "{text}");
    assert_eq!(held(&two), before);

    fs::write(two.join("own.txt"), "first\n").unwrap();
    let text = world.commit(&two, "own.txt", "two's piece");
    assert!(
        text.contains("is on the line.") && text.contains("stays"),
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
    assert!(!moved && text.contains("staged"), "{text}");
    assert_eq!(held(&two), before);
    git(&two, &["reset", "-q"]);
    let (moved, text) = world.line(&two, &["follow"]);
    assert!(moved, "{text}");
    assert_eq!(git(&two, &["status", "--porcelain"]), " M notes2.txt\n");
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
