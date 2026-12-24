#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT, number},
    own_folders::{World, held, said},
    support::{self, git},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";

impl World {
    pub(crate) fn place(&self) -> PathBuf {
        let mut places = fs::read_dir(self.base.join("state/line")).unwrap();
        places.next().unwrap().unwrap().path()
    }

    pub(crate) fn is_on(&self) -> bool {
        self.place().join("on").exists()
    }

    fn ignores(&self, what: &str) {
        let person = self.person();
        fs::write(person.join(".gitignore"), what).unwrap();
        git(&person, &["add", ".gitignore"]);
        git(&person, &["commit", "-q", "-m", "ignores"]);
        git(&person, &["push", "-q", "origin", "main"]);
    }

    fn uninstall(&self, purge: bool) -> (bool, String) {
        let mut langspan = self.command(support::langspan_executable(), &self.base);
        langspan.args(["uninstall", "--apply", "--home"]);
        langspan.arg(&self.base).arg("--state-dir");
        langspan.arg(self.base.join("state"));
        said(langspan.args(purge.then_some("--purge")))
    }
}

impl Agent<'_> {
    fn ends(&self) {
        self.event("SessionEnd", &self.world.person(), "", &json!({}));
    }
}

fn put(file: PathBuf, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn git_dir(folder: &Path) -> PathBuf {
    git(folder, &["rev-parse", "--absolute-git-dir"])
        .trim()
        .into()
}

#[test]
fn a_file_that_git_ignores_outlives_its_session() {
    let world = World::new();
    world.ignores("out/\ntarget/\nnode_modules\n");
    let config = world.base.join("state/config.json");
    fs::write(&config, r#"{"retention_days":7}"#).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let (on, text) = world.line(&world.person(), &["on"]);
    assert!(on && text.contains("for 7 days"), "{text}");
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    put(folder.join("out/report.csv"), "a,b\n");
    let tag = "Signature: 8a477f597d28d172789f06886806bc55\n";
    put(folder.join("target/CACHEDIR.TAG"), tag);
    put(folder.join("target/debug/big"), "x\n");
    put(folder.join("web/node_modules/a.js"), "x\n");
    let theirs = world.base.join("theirs");
    put(theirs.join("b.js"), "x\n");
    std::os::unix::fs::symlink(&theirs, folder.join("node_modules")).unwrap();
    agent.ends();
    support::wait_until("the caches to go", LIMIT, || {
        !folder.join("target").exists() && !folder.join("web/node_modules").exists()
    });
    let ended = git_dir(&folder).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    assert!(folder.join("out/report.csv").exists() && theirs.join("b.js").exists());

    let long_ago = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
    let ended = fs::File::options().write(true).open(ended).unwrap();
    ended.set_modified(long_ago).unwrap();
    support::wait_until("the folder to go", LIMIT, || !folder.exists());
    assert!(theirs.join("b.js").exists());
}

#[test]
fn a_kept_folder_is_looked_at_again_only_when_it_changed() {
    let mut world = World::new();
    let (tools, log) = (world.base.join("tools"), world.base.join("git.log"));
    fs::create_dir(&tools).unwrap();
    let real = std::env::split_paths(&world.path)
        .map(|folder| folder.join("git"))
        .find(|git| git.exists())
        .unwrap();
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
        log.display(),
        real.display()
    );
    support::write_executable(tools.join("git"), &script);
    let mut path = tools.into_os_string();
    path.push(":");
    path.push(&world.path);
    world.path = path;
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let (kept, goes) = (one.sent_away(), two.sent_away());
    fs::write(kept.join("unfinished.txt"), "x\n").unwrap();
    let tries = || {
        let log = fs::read_to_string(&log).unwrap_or_default();
        let remove = format!("worktree remove {}", kept.display());
        log.lines().filter(|line| line.contains(&remove)).count()
    };
    one.ends();
    support::wait_until("the first look", LIMIT, || tries() == 1);
    two.ends();
    support::wait_until("the other folder to go", LIMIT, || !goes.exists());
    let three = world.agent("0c0c0c0c-3333-4333-8333-000000000003");
    let goes = three.sent_away();
    three.ends();
    support::wait_until("one more folder to go", LIMIT, || !goes.exists());
    assert_eq!(tries(), 1);
    fs::remove_file(kept.join("unfinished.txt")).unwrap();
    support::wait_until("the changed folder to go", LIMIT, || !kept.exists());
}

#[test]
fn the_line_does_not_follow_the_branch_the_person_has_checked_out() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    git(&person, &["checkout", "-q", "-b", "other"]);
    let config = person.join(".langspan/land.json");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text.replace("main", "other")).unwrap();
    git(&person, &["commit", "-q", "-am", "lands elsewhere"]);
    git(&person, &["push", "-q", "origin", "other"]);
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    agent.write(&folder.join("a.txt"), "a\n").unwrap();
    agent.commits(&folder, "a.txt");
    world.lands("the piece to land on main", "a.txt");

    git(&person, &["rm", "-q", "-r", ".langspan"]);
    git(&person, &["commit", "-q", "-m", "older"]);
    let folder = world.agent(TWO).sent_away();
    world.piece(&folder, "b.txt");
    world.lands("the next piece to land on main", "b.txt");
    let (off, text) = world.line(&person, &["off"]);
    assert!(off && !world.is_on(), "{text}");
}

#[test]
fn an_agent_takes_nobodys_stash() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    fs::write(person.join("shared.txt"), "the person's own\n").unwrap();
    git(&person, &["stash", "-q"]);
    let agent = world.agent(ONE);
    let own = agent.sent_away();
    let folder = own.display();
    for command in [
        "git stash --all".to_owned(),
        format!("git -C {folder} stash pop"),
        format!("cd {folder} && git stash"),
        format!("cd {folder} && ls && git stash push -m list"),
        format!("cd {folder} && cd $PLACE && git stash pop"),
    ] {
        for _ in 0..2 {
            let refusal = agent.runs(&command).expect_err(&command);
            let whole = refusal.contains("Commit in your own folder instead")
                && refusal.contains(&folder.to_string());
            assert!(whole && refusal.len() <= 256, "{command}: {refusal}");
        }
    }
    agent
        .runs(&format!("cd {folder} && git stash list"))
        .unwrap();
    agent.runs("git stash show -p").unwrap();
    assert!(git(&person, &["stash", "list"]).contains("stash@{0}"));
}

#[test]
fn a_purge_leaves_unfinished_work_alone() {
    let world = World::new();
    world.ignores("out/\n");
    world.on();
    let folder = world.base.join("state/folders/person-1/claude-code-1");
    let name = folder.to_str().unwrap().to_owned();
    let (made, text) = world.line(&world.person(), &["folder", &name]);
    assert!(made, "{text}");
    let daemon = world.coordinator();
    drop(daemon);

    let unfinished = folder.join("unfinished.txt");
    let ignored = folder.join("out/report.csv");
    for file in [&unfinished, &ignored] {
        put(file.clone(), "x\n");
        let (purged, text) = world.uninstall(true);
        assert!(!purged && text.contains(&name), "{text}");
        assert!(file.exists() && world.is_on(), "{text}");
        fs::remove_file(file).unwrap();
    }
    git(&folder, &["config", "core.hooksPath", "/dev/null"]);
    put(folder.join("mine.txt"), "x\n");
    git(&folder, &["add", "mine.txt"]);
    git(&folder, &["commit", "-q", "-m", "nowhere else"]);
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(&name), "{text}");

    let commit = |message: &str, parents: &[&str]| {
        let mut args = vec!["commit-tree", "HEAD^{tree}", "-m", message];
        args.extend(parents.iter().flat_map(|parent| ["-p", *parent]));
        git(&folder, &args).trim().to_owned()
    };
    let (main, list) = (commit("main", &["HEAD^"]), commit("taken out", &["HEAD"]));
    let line = commit("line", &["HEAD^", &main, &list]);
    git(&folder, &["update-ref", "refs/langspan/line", &line]);
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(&name), "off the line: {text}");

    let (whole, text) = world.uninstall(false);
    assert!(whole && text.contains(&name), "{text}");
    assert!(!text.contains("rm -r"), "{text}");
    assert!(folder.join("mine.txt").exists());

    git(&folder, &["reset", "-q", "--hard", "HEAD^"]);
    let (purged, text) = world.uninstall(true);
    assert!(purged && !world.base.join("state").exists(), "{text}");
}

#[test]
fn a_lander_ends_with_the_line_and_pushes_nothing_more() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    world
        .during("echo $PPID > \"$HOME/lander\"; while [ ! -f \"$HOME/go\" ]; do sleep 0.1; done\n");
    world.piece(&folder, "a.txt");
    let lander = number(&world.base.join("lander"));
    let (off, text) = world.line(&world.person(), &["off"]);
    assert!(off && text.contains("a.txt"), "{text}");
    fs::write(world.base.join("go"), "").unwrap();
    support::process_gone(lander);
    assert_eq!(world.on_main(), ["base"]);

    fs::remove_file(world.base.join("lander")).unwrap();
    world.during("echo $PPID > \"$HOME/lander\"; echo error: no; exit 1\n");
    world.on();
    let lander = number(&world.base.join("lander"));
    support::wait_until("the lander to try again", LIMIT, || {
        world.lander_said().contains("goes on trying")
    });
    assert!(world.line(&world.person(), &["off"]).0);
    support::process_gone(lander);
}

#[test]
fn after_line_off_nobody_is_told_that_all_is_well() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.agent(ONE).sent_away(), world.agent(TWO).sent_away());
    fs::write(two.join("unfinished.txt"), "x\n").unwrap();
    let (off, text) = world.line(&world.person(), &["off"]);
    let names = |folder: &Path| text.contains(folder.to_str().unwrap());
    assert!(off && names(&two) && !names(&one), "{text}");
    fs::write(one.join("a.txt"), "a\n").unwrap();
    let said = world.commit(&one, "a.txt", "a.txt");
    assert!(
        said.contains("the line is off: this commit stays here and does not go to main"),
        "{said}"
    );
    assert!(!said.contains("is on the line."), "{said}");
    world.on();
    world.piece(&one, "b.txt");
    world.lands("both pieces to land", "b.txt");
    assert!(world.on_main().contains(&"a.txt".to_owned()));
}

#[test]
fn only_the_persons_own_checkout_is_the_persons() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    let nested = person.join(".claude/worktrees/one");
    let path = nested.to_str().unwrap();
    git(&person, &["worktree", "add", "-q", "--detach", path]);
    let before = held(&person);
    let agent = world.agent(ONE);
    let own = agent.sent_away();
    agent
        .runs(&format!(
            "cd {path} && mkdir t && echo x > a && git add -A && git commit -m x"
        ))
        .unwrap();
    for command in [
        "T=$(mktemp -d); cd \"$T\" && git init -q && echo x > a && git add a && touch b",
        "cd \"$W\" && git commit -am x",
    ] {
        let refused = agent.runs(command).is_err();
        assert!(!refused || agent.runs(command).is_ok(), "{command}");
    }
    agent.runs("cd ~ && touch x").unwrap();
    let away = world.base.join("away");
    fs::create_dir(&away).unwrap();
    let away = away.display();
    for command in [
        format!("mkdir -m 700 {away}/x; touch -t 202601010000 {away}/x -d '1 hour ago' {away}/y"),
        "n=$(wc -l < shared.txt); if (( n > 200 )); then head -5 shared.txt; fi".into(),
        "[[ -n x && b > a ]] && cat shared.txt".into(),
    ] {
        agent.runs(&command).expect(&command);
    }
    let here = person.display();
    for command in [
        "gh pr checkout 123".to_owned(),
        "gh pr co 123".to_owned(),
        format!("cd \"$W\"; echo x > {here}/a"),
        "[[ b > a ]] > new.txt".to_owned(),
    ] {
        for _ in 0..2 {
            agent.runs(&command).expect_err(&command);
        }
    }
    for how in ["--mine", "--shared"] {
        let mut commit = world.command(support::langspan_executable(), &person);
        commit.args([
            "commit",
            how,
            "-m",
            "x",
            "--session",
            &format!("claude-code.{ONE}"),
        ]);
        let (made, text) = said(commit.arg("shared.txt"));
        assert!(!made && text.contains("folder of your own"), "{text}");
    }
    assert_eq!(held(&person), before);
    assert!(own.exists());
}

#[test]
fn a_line_that_cannot_be_allowed_is_not_on() {
    let world = World::new();
    let settings = world.base.join(".claude/settings.json");
    fs::create_dir(world.base.join(".claude")).unwrap();
    let mut langspan = world.command(support::langspan_executable(), &world.base);
    langspan.args(["install", "--hosts", "claude-code", "--apply", "--home"]);
    langspan.arg(&world.base).arg("--state-dir");
    let (whole, text) = said(langspan.arg(world.base.join("state")));
    assert!(whole, "{text}");
    let installed: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    let mut wrong = installed;
    wrong["permissions"] = json!({"additionalDirectories": "not a list"});
    fs::write(&settings, wrong.to_string()).unwrap();
    let (on, text) = world.line(&world.person(), &["on"]);
    assert!(!on && !world.is_on(), "{text}");
}
