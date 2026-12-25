#![cfg(unix)]

use crate::{
    line_by_itself::LIMIT,
    own_folders::{World, held, said},
    support::{self, git},
};
use serde_json::json;
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
    path::Path,
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";

fn head(at: &Path) -> String {
    git(at, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn tip(world: &World) -> String {
    let line = git(&world.person(), &["rev-parse", "refs/langspan/line^1"]);
    line.trim().to_owned()
}

pub(crate) fn while_git_runs(world: &mut World, words: &str, before: bool, happens: &str) {
    fs::write(world.base.join("moment"), happens).unwrap();
    let moment = format!(
        "case \"$*\" in *'{words}'*) mv \"$HOME/moment\" \"$HOME/was\" 2>/dev/null && (unset GIT_INDEX_FILE GIT_DIR GIT_WORK_TREE; sh \"$HOME/was\") >> \"$HOME/how\" 2>&1 ;; esac"
    );
    let (first, last) = if before {
        (&*moment, ":")
    } else {
        (":", &*moment)
    };
    world.script(
        "bin/git",
        &format!(
            "#!/bin/sh\nPATH=\"${{PATH#*:}}\"\n{first}\ngit \"$@\"\nended=$?\n{last}\nexit $ended\n"
        ),
    );
    world.first_on_path();
}

#[test]
fn a_folder_moves_in_the_agents_own_next_call_and_the_agent_hears_it() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    fs::write(theirs.join("shared.txt"), "one\nother\nthree\n").unwrap();
    two.commits(&theirs, "shared.txt");
    fs::write(mine.join("a.txt"), "a\n").unwrap();
    git(&mine, &["add", "a.txt"]);
    git(&mine, &["commit", "-qm", "a.txt"]);
    let own = head(&mine);
    world.lands("both pieces to land", "a.txt");
    assert_eq!(head(&mine), own, "only the agent's own call moves it");

    let from_the_persons_checkout = format!("cd {} && git add a.txt", mine.display());
    let mut told = String::new();
    support::wait_until("the folder to move", LIMIT, || {
        told += &one.runs(&from_the_persons_checkout).unwrap();
        told.contains("now stands on")
    });
    assert!(told.contains("Others changed shared.txt."), "{told}");
    assert_eq!(head(&mine), tip(&world));
    let seen = fs::read_to_string(world.notes(&mine).join("langspan-line-seen"));
    let line = git(&world.person(), &["rev-parse", "refs/langspan/line"]);
    assert_eq!(seen.unwrap(), line, "the next call starts nothing");

    fs::write(mine.join("shared.txt"), "one\nother\nmine\n").unwrap();
    fs::write(theirs.join("shared.txt"), "again\nother\nthree\n").unwrap();
    two.commits(&theirs, "shared.txt");
    let before = held(&mine);
    support::wait_until("the agent to hear of its file", LIMIT, || {
        let told = one.runs(&from_the_persons_checkout).unwrap();
        told.contains("you have open: shared.txt")
    });
    let told = one.runs(&from_the_persons_checkout).unwrap();
    assert!(!told.contains("you have open"), "told twice: {told}");
    assert_eq!(held(&mine), before);
    git(&mine, &["checkout", "--", "shared.txt"]);
    one.runs(&from_the_persons_checkout).unwrap();
    assert_eq!(head(&mine), tip(&world));
}

fn folder_behind_the_line() -> (World, std::path::PathBuf) {
    let world = World::new();
    world.on();
    let folder = world.folder("first");
    world.made("new.txt", "new\n");
    let person = world.person();
    let line = git(
        &person,
        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "line"],
    );
    git(&person, &["update-ref", "refs/langspan/line", line.trim()]);
    (world, folder)
}

#[test]
fn settle_leaves_a_folder_off_a_temporary_line() {
    let (world, folder) = folder_behind_the_line();
    let _lock = world.another_landing();
    git(
        &world.person(),
        &["update-ref", "refs/langspan/line-aside", "HEAD^"],
    );
    let (ok, text) = world.line(&folder, &["settle"]);
    assert!(!ok && text.contains("landing is at work"), "{text}");
    assert!(!folder.join("new.txt").exists());
}

#[test]
fn a_dirty_folder_does_not_mark_the_new_line_as_seen() {
    let (world, folder) = folder_behind_the_line();
    let seen = world.notes(&folder).join("langspan-line-seen");
    let before = fs::read(&seen).unwrap();
    fs::write(folder.join("shared.txt"), "mine\n").unwrap();
    assert!(world.line(&folder, &["settle"]).0);
    assert_eq!(fs::read(&seen).unwrap(), before);
    git(&folder, &["checkout", "--", "shared.txt"]);
    assert!(world.line(&folder, &["settle"]).0);
    assert_eq!(head(&folder), tip(&world));
    assert_ne!(fs::read(&seen).unwrap(), before);
}

#[test]
fn a_write_in_the_very_moment_of_a_move_wins() {
    for written in ["one\nmine\nthree\n", "one\nother\nthree\n4\n5\n6\nmine\n"] {
        let mut world = World::new();
        let text = "one\ntwo\nthree\n4\n5\n6\nseven\n";
        world.project(&[("long.txt", text)]);
        let (one, two) = (world.folder("one"), world.folder("two"));
        fs::write(two.join("long.txt"), text.replace("two", "other")).unwrap();
        world.commit(&two, "long.txt", "theirs");
        let old = head(&one);
        let write = format!(
            "printf '{}' > '{}'",
            written.replace('\n', "\\n"),
            one.join("long.txt").display()
        );
        while_git_runs(&mut world, "checkout --quiet", true, &write);

        let (_, said) = world.line(&one, &["follow"]);
        assert!(world.base.join("was").exists(), "{said}");
        let kept = fs::read_to_string(one.join("long.txt")).unwrap();
        let how = fs::read_to_string(world.base.join("how")).unwrap_or_default();
        assert_eq!(kept, written, "{said}{how}");
        assert_eq!(head(&one), old, "{said}");
        assert!(!one.join(".git/index.lock").exists());
        let status = git(&one, &["status", "--porcelain"]);
        assert_eq!(status, " M long.txt\n");
        let (_, said) = world.line(&one, &["follow"]);
        assert!(said.contains("you have open: long.txt"), "{said}");
    }
}

#[test]
fn a_commit_in_the_very_moment_of_a_move_is_not_lost() {
    for (words, before) in [
        (
            "status --porcelain --no-renames --untracked-files=no",
            false,
        ),
        ("checkout --quiet", true),
        ("checkout --quiet", false),
    ] {
        let mut world = World::new();
        let (one, two) = (world.folder("one"), world.folder("two"));
        world.piece(&two, "theirs.txt");
        let commit = format!(
            "cd '{}' && echo x > mine.txt && git add mine.txt && git commit -qm mine",
            one.display()
        );
        while_git_runs(&mut world, words, before, &commit);
        let (_, said) = world.line(&one, &["follow"]);
        assert!(world.base.join("was").exists(), "{words}: {said}");
        let how = fs::read_to_string(world.base.join("how")).unwrap_or_default();
        assert!(one.join("mine.txt").exists(), "{words}: {said}{how}");
        if git(&one, &["log", "--format=%s", "-1"]) != "mine\n" {
            world.commit(&one, "mine.txt", "mine");
        }
        world.line(&one, &["follow"]);
        assert!(world.has("mine.txt") && world.has("theirs.txt"), "{words}");
        assert!(one.join("theirs.txt").exists(), "{words}");
        assert_eq!(head(&one), tip(&world), "{words}");
        assert_eq!(git(&one, &["status", "--porcelain"]), "", "{words}");
    }
}

#[test]
fn what_is_staged_or_committed_in_the_very_moment_of_a_move_stops_it() {
    for (now, shown) in [
        ("echo x > mine.txt && git add mine.txt", "A  mine.txt\n"),
        ("git commit -q --allow-empty -m mine", ""),
    ] {
        let mut world = World::new();
        let (one, two) = (world.folder("one"), world.folder("two"));
        world.piece(&two, "theirs.txt");
        let now = format!("cd '{}' && {now}", one.display());
        while_git_runs(&mut world, "status --porcelain", false, &now);
        let (_, said) = world.line(&one, &["follow"]);
        assert!(world.base.join("was").exists(), "{now}: {said}");
        assert!(!one.join("theirs.txt").exists(), "{now}: {said}");
        assert!(!one.join(".git/index.lock").exists(), "{now}: {said}");
        assert_eq!(git(&one, &["status", "--porcelain"]), shown, "{said}");
    }
}

#[test]
fn a_git_that_outlives_a_killed_move_ends_before_the_next_one_begins() {
    let mut world = World::new();
    world.project(&[(".gitattributes", "slow.txt filter=slow\n")]);
    let slow = support::until_there("$HOME/go");
    let slow = format!(": > \"$HOME/writes\"; {slow}; cat");
    git(&world.person(), &["config", "filter.slow.smudge", &slow]);
    let (one, two) = (world.folder("one"), world.folder("two"));
    world.piece(&one, "slow.txt");
    world.script(
        "bin/git",
        "#!/bin/sh\nPATH=\"${PATH#*:}\"\ncase \"$*\" in *checkout*) echo \"$*\" >> \"$HOME/moves\" ;; esac\nexec git \"$@\"\n",
    );
    world.first_on_path();
    let moves = || fs::read_to_string(world.base.join("moves")).unwrap();
    let mut first = world.command(support::langspan_executable(), &two);
    let mut first = first.args(["line", "follow"]).spawn().unwrap();
    let writes = || world.base.join("writes").exists();
    support::wait_until("Git to write the files", LIMIT, writes);
    first.kill().unwrap();
    first.wait().unwrap();

    let before = moves();
    let (moved, text) = world.line(&two, &["follow"]);
    assert!(!moved && text.contains("Git still writes"), "{text}");
    assert_eq!(moves(), before, "a second Git began");
    fs::write(world.base.join("go"), "").unwrap();
    let moved = || world.line(&two, &["follow"]).0;
    support::wait_until("the next move to go through", LIMIT, moved);
    assert_eq!(head(&two), tip(&world));
    assert_eq!(git(&two, &["status", "--porcelain"]), "");
}

#[test]
fn a_commit_calls_the_coordinator_at_once() {
    let world = World::new();
    world.on();
    let daemon = world.coordinator();
    let one = world.agent(ONE);
    let mine = one.sent_away();
    drop(daemon);
    let bell = world.base.join("state/land.sock");
    let _ = fs::remove_file(&bell);
    let bell = UnixDatagram::bind(bell).unwrap();
    bell.set_read_timeout(Some(LIMIT)).unwrap();
    git(&mine, &["commit", "-q", "--allow-empty", "-m", "a"]);
    let mine = mine.display();
    for run in [
        format!("cd {mine} && git commit -m a"),
        format!("git -C {mine} commit -m a"),
    ] {
        one.event(
            "PostToolUse",
            &world.person(),
            "Bash",
            &json!({"command": run}),
        );
        bell.recv(&mut [0]).unwrap();
    }
}

const IGNORED_HERE_AND_ADDED_BY_MAIN: [(&str, &str); 6] = [
    ("local.cfg", "local.cfg"),
    ("out", "out/x.txt"),
    ("link", "link/x.txt"),
    ("Upper.cfg", "upper.cfg"),
    ("\u{c9}v\u{e9}.cfg", "\u{e9}v\u{e9}.cfg"),
    ("kept/deep.txt", "kept"),
];

#[test]
fn a_move_never_writes_over_what_git_ignores() {
    for (mine, theirs) in IGNORED_HERE_AND_ADDED_BY_MAIN {
        let world = World::new();
        let [ignored, name] = [mine, theirs].map(|path| path.split('/').next().unwrap());
        world.project(&[(".gitignore", &format!("{ignored}\n")), ("a.txt", "a\n")]);
        let (one, two) = (world.folder("one"), world.folder("two"));
        let (mine, theirs) = (one.join(mine), two.join(theirs));
        fs::create_dir_all(mine.parent().unwrap()).unwrap();
        if ignored == "link" {
            std::os::unix::fs::symlink("only here\n", &mine).unwrap();
        } else {
            fs::write(&mine, "only here\n").unwrap();
        }
        let before = head(&one);
        fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        fs::write(&theirs, "theirs\n").unwrap();
        git(&two, &["add", "-f", theirs.to_str().unwrap()]);
        world.commit(&two, "a.txt", "theirs");
        let both_fit = one.join(name).symlink_metadata().is_err();
        assert!(!both_fit || ignored != name, "{ignored}");
        if both_fit {
            let (_, told) = world.line(&one, &["follow"]);
            assert_eq!(fs::read_to_string(&mine).unwrap(), "only here\n", "{told}");
            assert_eq!(head(&one), tip(&world), "{ignored}: {told}");
            assert_eq!(fs::read_to_string(one.join(name)).unwrap(), "theirs\n");
            assert_eq!(git(&one, &["status", "--porcelain"]), "", "{told}");
            continue;
        }
        for killed in ["", "planned", ""] {
            let mut follow = world.command(support::langspan_executable(), &one);
            follow.env("LANGSPAN_TEST_MOVE_KILLED", killed);
            let (_, told) = said(follow.args(["line", "follow"]));
            let kept = match fs::read_link(&mine) {
                Ok(leads) => leads.to_str().unwrap().to_owned(),
                Err(_) => fs::read_to_string(&mine).unwrap_or_default(),
            };
            assert_eq!(kept, "only here\n", "{ignored} {killed}: {told}");
            assert_eq!(head(&one), before, "{ignored}: {told}");
            let is_told = told.contains(&format!("in the way here: {name}"));
            assert!(!killed.is_empty() || is_told, "{ignored}: {told}");
        }
        let (settled, said) = world.line(&one, &["settle"]);
        assert!(settled && !one.join(".git/index.lock").exists(), "{said}");
        assert_eq!(git(&one, &["status", "--porcelain"]), "", "{said}");
        match mine.symlink_metadata().unwrap().is_symlink() || ignored != "kept" {
            true => fs::remove_file(&mine).unwrap(),
            false => fs::remove_dir_all(one.join(ignored)).unwrap(),
        }
        let (_, said) = world.line(&one, &["follow"]);
        assert_eq!(head(&one), tip(&world), "{ignored}: {said}");
        assert_eq!(git(&one, &["status", "--porcelain"]), "", "{ignored}");
    }
}

#[test]
fn a_file_that_cannot_be_written_never_looks_like_the_agents_change() {
    let world = World::new();
    world.project(&[("shut/a.txt", "a\n")]);
    let (one, two) = (world.folder("one"), world.folder("two"));
    fs::write(two.join("shut/a.txt"), "theirs\n").unwrap();
    world.commit(&two, "shut/a.txt", "theirs");
    let shut = one.join("shut");
    let before = head(&one);
    let may = |mode| fs::set_permissions(&shut, fs::Permissions::from_mode(mode)).unwrap();
    may(0o555);
    let (_, said) = world.line(&one, &["follow"]);
    may(0o755);
    assert_eq!(head(&one), before, "{said}");
    let (followed, said) = world.line(&one, &["follow"]);
    assert!(followed, "{said}");
    assert_eq!(head(&one), tip(&world), "{said}");
    assert_eq!(git(&one, &["status", "--porcelain"]), "", "{said}");
}

#[test]
fn a_tracked_file_that_main_renames_in_case_or_makes_a_folder_is_no_hindrance() {
    let world = World::new();
    world.project(&[("name.md", "n\n"), ("thing", "t\n")]);
    let (one, two) = (world.folder("one"), world.folder("two"));
    git(&two, &["mv", "name.md", "moved.md"]);
    git(&two, &["mv", "moved.md", "Name.md"]);
    git(&two, &["rm", "-q", "thing"]);
    fs::create_dir(two.join("thing")).unwrap();
    fs::write(two.join("thing/x.txt"), "x\n").unwrap();
    git(&two, &["add", "."]);
    world.commits(&two, &["-m", "names"]);
    let (_, said) = world.line(&one, &["follow"]);
    assert_eq!(head(&one), tip(&world), "{said}");
    assert_eq!(git(&one, &["status", "--porcelain"]), "", "{said}");
    assert!(one.join("thing/x.txt").exists());
}

#[test]
fn a_clean_folder_moves_with_few_git_processes() {
    let mut world = World::new();
    let (one, two) = (world.folder("one"), world.folder("two"));
    world.piece(&two, "theirs.txt");
    world.script(
        "bin/git",
        "#!/bin/sh\nPATH=\"${PATH#*:}\"\necho \"$*\" >> \"$HOME/calls\"\nexec git \"$@\"\n",
    );
    world.first_on_path();
    let (moved, text) = world.line(&one, &["settle"]);
    assert!(moved && one.join("theirs.txt").exists(), "{text}");
    let calls = fs::read_to_string(world.base.join("calls")).unwrap();
    let count = calls.lines().count();
    assert!(count <= 9, "{count}: {calls}");
}

#[test]
fn a_move_that_takes_longer_than_a_hook_is_no_accident() {
    let mut world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    two.write(&theirs.join("theirs.txt"), "x\n").unwrap();
    two.commits(&theirs, "theirs.txt");
    let waits = support::until_there("$HOME/go");
    drop((one, two));
    while_git_runs(&mut world, "checkout --quiet", true, &waits);
    let one = world.agent(ONE);
    let refusal = one.write(&mine.join("a.txt"), "x\n").unwrap_err();
    let moves = "Your folder is moving to the newest main. Do this again in a moment.";
    assert_eq!(refusal, moves);
    fs::write(world.base.join("go"), "").unwrap();
    support::wait_until("the write to go through", LIMIT, || {
        one.write(&mine.join("a.txt"), "x\n").is_ok()
    });
    assert!(mine.join("theirs.txt").exists());
}
