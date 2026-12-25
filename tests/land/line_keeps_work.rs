#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT, number},
    own_folders::{World, held, said},
    support::{self, git},
};
use serde_json::json;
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
        self.place().join("on").exists() && !self.place().join("off").exists()
    }

    fn ignores(&self, what: &str) {
        let person = self.person();
        fs::write(person.join(".gitignore"), what).unwrap();
        git(&person, &["add", ".gitignore"]);
        git(&person, &["commit", "-q", "-m", "ignores"]);
        git(&person, &["push", "-q", "origin", "main"]);
    }

    pub(crate) fn uninstall(&self, purge: bool) -> (bool, String) {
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
    let (on, text) = world.switches_on(&[]);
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
    let ended = world.notes(&folder).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    let two = world.agent(TWO);
    let goes = two.sent_away();
    two.ends();
    support::wait_until("an empty folder to go", LIMIT, || !goes.exists());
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
        let look = |line: &&str| {
            line.contains(kept.to_str().unwrap()) && line.contains("status --porcelain --untracked")
        };
        log.lines().filter(look).count()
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
    let agent = world.agent(ONE);
    let (folder, next) = (agent.sent_away(), world.agent(TWO).sent_away());
    git(&person, &["checkout", "-q", "-b", "other"]);
    let config = person.join(".langspan/land.json");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text.replace("main", "other")).unwrap();
    git(&person, &["commit", "-q", "-am", "lands elsewhere"]);
    git(&person, &["push", "-q", "origin", "other"]);
    agent.write(&folder.join("a.txt"), "a\n").unwrap();
    agent.commits(&folder, "a.txt");
    world.lands("the piece to land on main", "a.txt");

    git(&person, &["rm", "-q", "-r", ".langspan"]);
    git(&person, &["commit", "-q", "-m", "older"]);
    world.piece(&next, "b.txt");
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
        format!(
            "cd {folder} && ls && git -C {} stash push -m list",
            person.display()
        ),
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
    fs::write(own.join("shared.txt"), "the agent's own\n").unwrap();
    for command in ["push", "pop"] {
        let text = format!("cd {folder} && git stash {command}");
        agent.runs(&text).unwrap();
        git(&own, &["stash", command]);
    }
    let kept = fs::read_to_string(own.join("shared.txt")).unwrap();
    assert_eq!(kept, "the agent's own\n");
    let theirs = git(&person, &["stash", "show", "-p"]);
    assert!(theirs.contains("+the person's own"), "{theirs}");
}

#[test]
fn a_purge_leaves_unfinished_work_alone() {
    let world = World::new();
    world.ignores("out/\n");
    world.on();
    let folder = world.base.join("state/folders/.person-1/claude-code-1");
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
    put(folder.join("mine.txt"), "x\n");
    git(&folder, &["add", "mine.txt"]);
    git(&folder, &["commit", "-q", "-m", "nowhere else"]);
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(&name), "{text}");

    let person = world.person();
    let mine = git(&folder, &["rev-parse", "HEAD"]);
    let commit = |message: &str, parents: &[&str]| {
        let mut args = vec!["commit-tree", "HEAD^{tree}", "-m", message];
        args.extend(parents.iter().flat_map(|parent| ["-p", *parent]));
        git(&person, &args).trim().to_owned()
    };
    let main = commit("main", &["HEAD"]);
    let list = commit("taken out", &[mine.trim()]);
    let line = commit("line", &["HEAD", &main, &list]);
    git(&person, &["update-ref", "refs/langspan/line", &line]);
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
    let holds = support::until_there("$HOME/go");
    world.during(&format!("echo $PPID > \"$HOME/lander\"; {holds}"));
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
        said.contains("the line is off") && said.contains("langspan line land"),
        "{said}"
    );
    assert!(world.has("a.txt") && world.on_main() == ["base"], "{said}");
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
    let here = person.display();
    for command in [
        "T=$(mktemp -d); cd \"$T\" && git init -q && echo x > a && git add a && touch b",
        "cd \"$W\" && git commit -am x",
        &format!("cd {path} && (cd {here} && git log -3) && touch x"),
        &format!("cd {path} && cd {here} && git log -3 && cd - && touch x"),
        "(cd /tmp && ls); rm a.txt",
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
    let two = world.agent(TWO);
    two.runs("(cd /tmp && ls); rm a.txt").unwrap_err();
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

fn release_checked_out(world: &World) {
    let person = world.person();
    git(&person, &["checkout", "-q", "-b", "release"]);
    let config = person.join(".langspan/land.json");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text.replace("\"main\"", "\"release\"")).unwrap();
    git(&person, &["commit", "-qam", "release"]);
    git(&person, &["push", "-q", "origin", "release"]);
}

fn released(world: &World) -> String {
    git(&world.base.join("hub"), &["log", "--format=%s", "release"])
}

#[test]
fn pieces_never_go_to_another_branch_than_the_one_they_were_made_for() {
    let world = World::new();
    world.on();
    let folder = world.folder("one");
    world.piece(&folder, "a.txt");
    release_checked_out(&world);
    for _ in 0..2 {
        let (on, text) = world.switches_on(&[]);
        let names = |what: &str| text.contains(what);
        assert!(!on && names("main") && names("release"), "{text}");
        assert!(names("a.txt"), "{text}");
        let (_, text) = world.line(&world.person(), &["off"]);
        assert!(text.contains("not on main"), "{text}");
    }
    git(&world.person(), &["checkout", "-q", "main"]);
    world.on();
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(
        landed && world.on_main().contains(&"a.txt".into()),
        "{text}"
    );

    git(&world.person(), &["checkout", "-q", "release"]);
    world.on();
    let folder = world.folder("two");
    world.piece(&folder, "b.txt");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed && released(&world).contains("b.txt"), "{text}");
    assert!(!released(&world).contains("a.txt"));
    assert!(!world.on_main().contains(&"b.txt".into()));
}

#[test]
fn a_lander_ends_when_the_line_goes_somewhere_else() {
    let world = World::new();
    world.on();
    release_checked_out(&world);
    let folder = world.folder("one");
    let holds = support::until_there("$HOME/go");
    world.during(&format!("echo $PPID > \"$HOME/lander\"; {holds}"));
    world.piece(&folder, "a.txt");
    let _daemon = world.coordinator();
    let lander = number(&world.base.join("lander"));
    fs::write(world.place().join("lands"), "origin\nrelease").unwrap();
    fs::remove_file(world.place().join("waiting")).unwrap();
    fs::write(world.base.join("go"), "").unwrap();
    support::process_gone(lander);
    assert_eq!(world.on_main(), ["base"]);
    assert_eq!(released(&world), "release\nbase\n");
}

#[test]
fn new_files_that_a_setting_hides_are_unfinished_work() {
    let world = World::new();
    world.on();
    let daemon = world.coordinator();
    git(
        &world.person(),
        &["config", "status.showUntrackedFiles", "no"],
    );
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    fs::write(folder.join("new.txt"), "x\n").unwrap();
    let ended = world.notes(&folder).join("langspan-ended");
    agent.ends();
    support::wait_until("the end to be noted", LIMIT, || {
        ended.exists() || !folder.exists()
    });
    let two = world.agent(TWO);
    let looked_at = two.sent_away();
    two.ends();
    support::wait_until("the empty folder to go", LIMIT, || !looked_at.exists());
    assert!(folder.join("new.txt").exists());
    drop(daemon);
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(folder.to_str().unwrap()), "{text}");
    assert!(folder.join("new.txt").exists());
}

#[test]
fn a_kept_folder_goes_also_when_nobody_remembers_its_session() {
    let world = World::new();
    world.ignores("out/\n");
    let config = world.base.join("state/config.json");
    fs::write(&config, r#"{"retention_days":7}"#).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    world.on();
    let daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    put(folder.join("out/report.csv"), "a,b\n");
    agent.ends();
    let ended = world.notes(&folder).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    drop(daemon);
    let two_hours = 2 * 60 * 60 * 1000;
    fs::write(world.base.join("clock-ahead"), two_hours.to_string()).unwrap();
    let long_ago = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
    let note = fs::File::options().write(true).open(&ended).unwrap();
    note.set_modified(long_ago).unwrap();
    let _daemon = world.coordinator();
    support::wait_until("the folder to go", LIMIT, || !folder.exists());
}

#[test]
fn a_piece_that_landed_under_another_commit_id_is_finished() {
    let world = World::new();
    world.on();
    let folder = world.base.join("state/folders/person-1/claude-code-1");
    let name = folder.to_str().unwrap().to_owned();
    let made = ["folder", &name, &format!("claude-code.{ONE}")];
    assert!(world.line(&world.person(), &made).0);
    let daemon = world.coordinator();
    let called = world.place().join("waiting");
    support::wait_until("the first lander to rest", LIMIT, || !called.exists());
    drop(daemon);
    world.end_landers();
    world.piece(&folder, "a.txt");
    fs::write(world.person().join("b.txt"), "b\n").unwrap();
    git(&world.person(), &["add", "b.txt"]);
    git(&world.person(), &["commit", "-qm", "b.txt"]);
    git(&world.person(), &["push", "-q", "origin", "main"]);
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert_eq!(world.on_main(), ["a.txt", "b.txt", "base"], "{text}");
    assert!(landed);
    let (off, text) = world.line(&world.person(), &["off"]);
    assert!(off && !text.contains("Unfinished"), "{text}");

    let landed = git(&folder, &["rev-parse", "HEAD"]);
    fs::write(folder.join("a.txt"), "changed\n").unwrap();
    git(&folder, &["commit", "-qa", "--amend", "--no-edit"]);
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(&name), "{text}");
    git(&folder, &["reset", "-q", "--hard", landed.trim()]);
    let (purged, text) = world.uninstall(true);
    assert!(purged, "{text}");
}

#[test]
fn what_somebody_else_made_never_goes_to_main_from_an_agents_folder() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    git(&person, &["checkout", "-q", "-b", "feature"]);
    put(person.join("unfinished.txt"), "x\n");
    git(&person, &["add", "."]);
    git(&person, &["commit", "-qm", "unfinished"]);
    let unfinished = git(&person, &["rev-parse", "HEAD"]);
    git(&person, &["checkout", "-q", "main"]);
    world.piece(&world.folder("first"), "first.txt");
    world.lands("main to go on", "first.txt");

    let onto = "origin/main";
    let ways: [(&str, &[&[&str]]); 8] = [
        ("checkout", &[&["checkout", "-q", "--detach", "feature"]]),
        ("switch", &[&["checkout", "-q", "-b", "mine", "feature"]]),
        (
            "forward",
            &[&["checkout", "-q", "feature~"], &["merge", "-q", "feature"]],
        ),
        (
            "merge",
            &[&["merge", "-q", "--no-ff", "--no-edit", "feature"]],
        ),
        (
            "amend",
            &[
                &["checkout", "-q", "--detach", "feature"],
                &["commit", "-q", "--amend", "-m", "theirs"],
            ],
        ),
        (
            "rebase",
            &[
                &["checkout", "-q", "--detach", "feature"],
                &["rebase", "-q", onto],
            ],
        ),
        (
            "rebase and amend",
            &[
                &["checkout", "-q", "--detach", "feature"],
                &["rebase", "-q", onto],
                &["commit", "-q", "--amend", "-m", "theirs"],
            ],
        ),
        ("reset", &[&["reset", "-q", "--hard", "feature"]]),
    ];
    for (name, way) in ways {
        let folder = world.folder(name);
        for step in way {
            let (done, text) = said(world.command("git", &folder).args(*step));
            assert!(done, "{name}: {text}");
            assert!(!text.contains("is on the line."), "{name}: {text}");
        }
        let file = format!("{name}.txt");
        put(folder.join(&file), "x\n");
        let text = world.commit(&folder, &file, &file);
        let named = matches!(name, "amend" | "rebase" | "rebase and amend")
            || text.contains("is on the branch ");
        assert!(
            named && text.contains("you did not make it here"),
            "{name}: {text}"
        );
        assert!(!text.contains("is on the line."), "{name}: {text}");
        assert!(!world.has("unfinished.txt"), "{name}");
        let own = git(&folder, &["rev-parse", "HEAD"]);
        let (back, text) = world.line(&folder, &["back", own.trim()]);
        assert!(
            !back && text.contains("you did not make it here"),
            "{name}: {text}"
        );
    }

    let folder = world.place_for("checkout");
    let text = world.line(&folder, &["follow"]).1;
    let mut told = text.split('`').skip(1).step_by(2);
    let picks = |step: &str| {
        let (done, text) = said(world.command("sh", &folder).args(["-c", step]));
        assert!(done, "{step}: {text}");
    };
    picks(told.next().unwrap());
    picks(told.next().unwrap());
    assert_eq!(told.next(), Some("langspan line follow"));
    let (_, text) = world.line(&folder, &["follow"]);
    assert!(text.contains("is on the line."), "{text}");
    world.lands("the agent's own to land", "checkout.txt");
    assert!(!world.has("unfinished.txt"));
    picks(&format!("git cherry-pick {unfinished}"));
    let (_, text) = world.line(&folder, &["follow"]);
    assert!(text.contains("is on the line."), "{text}");
    world.lands("what the person wants on main", "unfinished");
}

#[test]
fn what_an_agent_made_in_any_way_goes_to_main() {
    let world = World::new();
    git(
        &world.person(),
        &["config", "core.logAllRefUpdates", "false"],
    );
    world.on();
    let _daemon = world.coordinator();
    let folder = world.folder("one");
    let makes = |file: &str| {
        put(folder.join(file), "x\n");
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-q", "-m", file]);
    };
    git(&folder, &["checkout", "-q", "-b", "side"]);
    makes("a.txt");
    git(&folder, &["commit", "-q", "--amend", "-m", "amended"]);
    git(&folder, &["checkout", "-q", "--detach", "HEAD~"]);
    makes("b.txt");
    git(&folder, &["rebase", "-q", "side"]);
    git(&folder, &["commit", "-q", "--amend", "-m", "again"]);
    git(&folder, &["checkout", "-q", "-b", "other", "HEAD~"]);
    makes("c.txt");
    git(&folder, &["merge", "-q", "--no-edit", "HEAD@{2}"]);
    let (_, text) = world.line(&folder, &["follow"]);
    assert_eq!(text.matches("is on the line.").count(), 3, "{text}");
    world.lands("all to land", "c.txt");
    assert!(world.has("b.txt") && world.has("a.txt"));

    let agent = world.agent(ONE);
    let own = agent.sent_away();
    for how in ["--mine", "--shared"] {
        let file = format!("by{how}.txt");
        agent.write(&own.join(&file), "x\n").unwrap();
        let session = format!("claude-code.{ONE}");
        let mut commit = world.command(support::langspan_executable(), &own);
        commit.args(["commit", how, "-m", &file, "--session", &session]);
        let (made, text) = said(commit.arg(&file));
        assert!(made, "{text}");
        world.lands("LangSpan's own commit to land", &file);
    }

    let log = git_dir(&folder).join("logs/HEAD");
    makes("d.txt");
    fs::write(&log, "").unwrap();
    let (given, text) = world.line(&folder, &["follow"]);
    assert!(!given && text.contains("not in Git's log"), "{text}");
    assert!(!world.has("d.txt") && folder.join("d.txt").exists());
}

#[test]
fn first_stash_names_the_work_left_in_the_persons_checkout() {
    let world = World::new();
    let agent = world.agent(ONE);
    let person = world.person();
    let file = format!("{}.txt", "draft".repeat(27));
    agent.write(&person.join(&file), "unfinished\n").unwrap();
    let before = held(&person);
    world.on();
    let refusal = agent.runs("git stash").unwrap_err();
    for part in [
        "shared with the person",
        &person.display().to_string(),
        &file,
        "write it again here",
    ] {
        assert!(refusal.contains(part), "{refusal}");
    }
    let folder = agent.sent_away();
    assert!(refusal.contains(folder.to_str().unwrap()));
    assert!(!folder.join(&file).exists());
    assert_eq!(held(&person), before);
    assert_eq!(
        fs::read_to_string(person.join(file)).unwrap(),
        "unfinished\n"
    );
}
