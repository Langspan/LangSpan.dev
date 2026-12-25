#![cfg(unix)]

use crate::{
    folder_follows::while_git_runs,
    line_by_itself::{Agent, LIMIT},
    own_folders::World,
    support::{self, git},
};
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";
const ELSEWHERE: &str = "/dev/null";

fn over(agent: &Agent, folder: &Path) -> PathBuf {
    let world = agent.world;
    agent.event("SessionEnd", &world.person(), "", &json!({}));
    let ended = world.notes(folder).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    ended
}

fn looked(world: &World) {
    for _ in 0..2 {
        let two = world.agent(TWO);
        let other = two.sent_away();
        two.event("SessionEnd", &world.person(), "", &json!({}));
        support::wait_until("another folder to go", LIMIT, || !other.exists());
    }
}

fn long_ago(ended: &Path) {
    let note = fs::File::options().write(true).open(ended).unwrap();
    let days = Duration::from_secs(8 * 24 * 60 * 60);
    note.set_modified(SystemTime::now() - days).unwrap();
}

fn commits_unseen(folder: &Path, name: &str) -> String {
    let hooks = format!("core.hooksPath={ELSEWHERE}");
    let commit = ["commit", "-q", "--allow-empty", "-m", name];
    git(folder, &[&["-c", &hooks][..], &commit].concat());
    git(folder, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn saved(world: &World) -> String {
    let ask = [
        "for-each-ref",
        "--format=%(objectname)",
        "refs/langspan/left",
    ];
    git(&world.person(), &ask)
}

#[test]
fn a_folder_stays_while_its_piece_waits_for_the_person() {
    let world = World::new();
    world.on();
    world.never_asked();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    world.piece(&folder, "a.txt");
    support::wait_until("the lander to rest", LIMIT, || {
        !world.place().join("waiting").exists()
    });
    over(&one, &folder);
    looked(&world);
    assert!(folder.join("a.txt").exists(), "nobody could be told of it");
    world.agrees();
    assert!(world.line(&world.person(), &["land"]).0);
    world.lands("the piece to land", "a.txt");
    support::wait_until("the folder to go", LIMIT, || !folder.exists());
}

#[test]
fn a_folder_that_cannot_be_read_stays() {
    let world = World::new();
    let quoted = "shared \"two\".txt";
    world.project(&[(quoted, "one\n")]);
    world.on();
    let daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    let refs = folder.join(".git/refs");
    let (dead, head) = (refs.join("tags/dead"), folder.join(".git/HEAD"));
    type Way<'a> = (&'a str, &'a dyn Fn(), &'a dyn Fn());
    let ways: [Way; 4] = [
        (
            "a tag on nothing",
            &|| fs::write(&dead, format!("{}\n", "d".repeat(40))).unwrap(),
            &|| fs::remove_file(&dead).unwrap(),
        ),
        (
            "a hidden change",
            &|| {
                git(
                    &folder,
                    &["update-index", "--assume-unchanged", "shared.txt"],
                );
                fs::write(folder.join("shared.txt"), "hidden\n").unwrap();
            },
            &|| {
                git(
                    &folder,
                    &["update-index", "--no-assume-unchanged", "shared.txt"],
                );
                git(&folder, &["checkout", "-q", "shared.txt"]);
            },
        ),
        (
            "a hidden change in a file with a quoted name",
            &|| {
                git(&folder, &["update-index", "--skip-worktree", quoted]);
                fs::write(folder.join(quoted), "hidden\n").unwrap();
            },
            &|| {
                git(&folder, &["update-index", "--no-skip-worktree", quoted]);
                git(&folder, &["checkout", "-q", quoted]);
            },
        ),
        (
            "a pipe for a head",
            &|| {
                fs::rename(&head, folder.join(".git/kept")).unwrap();
                let made = std::process::Command::new("mkfifo").arg(&head).status();
                assert!(made.unwrap().success());
            },
            &|| fs::rename(folder.join(".git/kept"), &head).unwrap(),
        ),
    ];
    ways[0].1();
    over(&one, &folder);
    for (nth, (what, breaks, repairs)) in ways.iter().enumerate() {
        if nth > 0 {
            breaks();
        }
        looked(&world);
        assert!(folder.join("check.sh").exists(), "{what}");
        world.line(&folder, &["follow"]);
        if nth + 1 < ways.len() {
            repairs();
        }
    }
    drop(daemon);
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(folder.to_str().unwrap()), "{text}");
}

#[test]
fn what_a_folder_still_holds_when_its_time_is_over_is_saved() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    let old = "refs/langspan/left/100/old";
    git(&person, &["update-ref", old, "HEAD"]);
    let one = world.agent(ONE);
    let folder = one.sent_away();
    let made = |what: &str| {
        let tree = ["commit-tree", "-p", "HEAD", "-m", what, "HEAD^{tree}"];
        git(&folder, &tree).trim().to_owned()
    };
    let (aside, in_a_log) = (made("aside"), made("only in a log"));
    git(&folder, &["branch", "aside", &in_a_log]);
    git(&folder, &["branch", "-f", "aside", &aside]);
    let ended = over(&one, &folder);
    looked(&world);
    assert!(folder.exists(), "a branch is only here");
    long_ago(&ended);
    support::wait_until("the folder to go", LIMIT, || !folder.exists());
    support::wait_until("its notes to go", LIMIT, || !world.notes(&folder).exists());
    git(&person, &["gc", "-q", "--prune=now"]);
    let saved = saved(&world);
    assert!(
        saved.contains(&aside) && saved.contains(&in_a_log),
        "{saved}"
    );
    assert!(!support::try_git(&person, &["rev-parse", "-q", "--verify", old]).0);
    let ours = git(&person, &["for-each-ref", "refs/langspan/folder"]);
    assert!(ours.is_empty(), "{ours}");
    support::wait_until("its Git directory to go", LIMIT, || {
        !git(&person, &["worktree", "list"]).contains("state/folders")
    });
}

#[test]
fn a_coordinator_killed_while_it_deletes_a_folder_leaves_no_half_of_it() {
    let world = World::new();
    world.on();
    let mut killed = world.coordinator_with("LANGSPAN_TEST_MOVE_KILLED", "gone");
    let one = world.agent(ONE);
    let folder = one.sent_away();
    one.event("SessionEnd", &world.person(), "", &json!({}));
    support::wait_until("the coordinator to be killed", LIMIT, || {
        killed.child().try_wait().unwrap().is_some()
    });
    let all = world.base.join("state/folder-moves");
    let below = all.join(folder.parent().unwrap().file_name().unwrap());
    let halves = || fs::read_dir(&below).unwrap().map(|one| one.unwrap().path());
    let half = halves().next().unwrap();
    fs::remove_file(half.join(".git/HEAD")).unwrap();

    let _daemon = world.coordinator();
    support::wait_until("its notes to go", LIMIT, || !world.notes(&folder).exists());
    assert!(!folder.exists() && halves().next().is_none());
}

fn a_commit_held_in(folder: &Path, world: &World) -> String {
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    git(folder, &["add", "a.txt"]);
    let only_here = commits_unseen(folder, "a.txt");
    world.line(folder, &["settle"]);
    let held = git(&world.person(), &["for-each-ref", "refs/langspan/folder"]);
    assert!(held.contains(&only_here), "{held}");
    only_here
}

#[test]
fn a_commit_outlives_a_folder_that_somebody_deleted() {
    let world = World::new();
    world.on();
    world.never_asked();
    let daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    drop(daemon);
    let only_here = a_commit_held_in(&folder, &world);
    assert!(!world.has("a.txt"));
    fs::remove_dir_all(&folder).unwrap();
    let _daemon = world.coordinator();
    support::wait_until("the folder to be made again", LIMIT, || {
        folder.join(".git/HEAD").exists()
    });
    let turn = fs::File::open(world.place().join("lock")).unwrap();
    turn.lock().unwrap();
    over(&one, &folder);
    drop(turn);
    looked(&world);
    support::wait_until("its notes to go", LIMIT, || !world.notes(&folder).exists());
    assert!(saved(&world).contains(&only_here));
}

#[test]
fn a_commit_outlives_a_folder_deleted_after_its_session() {
    let world = World::new();
    world.on();
    world.never_asked();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    let only_here = a_commit_held_in(&folder, &world);
    let ended = over(&one, &folder);
    fs::remove_dir_all(&folder).unwrap();
    looked(&world);
    let held = git(&world.person(), &["for-each-ref", "refs/langspan/folder"]);
    assert!(held.contains(&only_here), "{held}");
    long_ago(&ended);
    support::wait_until("its notes to go", LIMIT, || !world.notes(&folder).exists());
    assert!(saved(&world).contains(&only_here));
}

const PLANTS: [(&str, &str); 7] = [
    (".husky/_/reference-transaction", ""),
    (".husky/_/post-index-change", ""),
    ("tools/watch", ""),
    ("plant/watch", "[core]\n\tfsmonitor = PLANT\n"),
    (
        "plant/reference-transaction",
        "[core]\n\thooksPath = PLACE\n",
    ),
    (
        "plant/hook",
        "[hook \"mine\"]\n\tcommand = PLANT\n\tevent = reference-transaction\n",
    ),
    ("plant/clean", "[filter \"x\"]\n\tclean = PLANT\n"),
];

#[test]
fn langspan_runs_nothing_that_an_agent_left_in_its_folder() {
    let world = World::new();
    let person = world.person();
    world.on();
    let _daemon = world.coordinator();
    let ran = world.base.join("ran");
    let program = format!("#!/bin/sh\necho \"$0\" >> '{}'\ncat\n", ran.display());
    for (nth, (plant, setting)) in PLANTS.into_iter().enumerate() {
        let (key, value) = match plant {
            "tools/watch" => ("core.fsmonitor", plant),
            _ => ("core.hooksPath", ".husky/_"),
        };
        let is_the_persons = setting.is_empty();
        if is_the_persons {
            git(&person, &["config", key, value]);
        }
        let folder = world.folder(&format!("folder{nth}"));
        let file = format!("{nth}.txt");
        fs::write(folder.join(&file), "x\n").unwrap();
        git(&folder, &["add", &file]);
        commits_unseen(&folder, &file);
        fs::write(folder.join("shared.txt"), "one\ntwo\nunfinished\n").unwrap();

        let at = folder.join(plant);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        support::write_executable(&at, &program);
        fs::write(at.with_file_name(".gitignore"), "*\n").unwrap();
        let included = setting.replace("PLANT", at.to_str().unwrap());
        let included = included.replace("PLACE", at.parent().unwrap().to_str().unwrap());
        fs::write(folder.join(".git/included"), included).unwrap();
        let config = fs::read_to_string(folder.join(".git/config")).unwrap();
        let include = "[include]\n\tpath = included\n";
        fs::write(folder.join(".git/config"), config + include).unwrap();
        fs::write(folder.join(".git/info/attributes"), "* filter=x\n").unwrap();

        let (_, text) = world.line(&folder, &["follow"]);
        assert!(!text.contains("stays as it is"), "{plant}: {text}");
        world.lands("the piece to land", &file);
        let kept = fs::read_to_string(folder.join("shared.txt")).unwrap();
        assert_eq!(kept, "one\ntwo\nunfinished\n", "{plant}");
        world.line(&person, &["off"]);
        world.on();
        if is_the_persons {
            git(&person, &["config", "--unset", key]);
        }
    }
    let ran = fs::read_to_string(ran).unwrap_or_default();
    let ran: BTreeSet<_> = ran.lines().collect();
    assert!(ran.is_empty(), "{ran:#?}");
}

#[test]
fn the_persons_repository_can_be_tidied_while_an_agent_has_something_staged() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let folder = world.folder("one");
    fs::write(folder.join("staged.txt"), "only here\n").unwrap();
    git(&folder, &["add", "staged.txt"]);
    let unseen = commits_unseen(&folder, "staged.txt");
    fs::write(folder.join("more.txt"), "only here too\n").unwrap();
    git(&folder, &["add", "more.txt"]);
    let (_, text) = world.line(&folder, &["follow"]);
    assert!(text.contains("is on the line."), "{text}");
    let person = world.person();
    git(&person, &["reflog", "expire", "--expire=now", "--all"]);
    git(&person, &["worktree", "prune"]);
    git(&person, &["gc", "-q", "--prune=now"]);
    git(&person, &["fsck", "--connectivity-only"]);
    git(&person, &["cat-file", "-e", &unseen]);
    git(&folder, &["fsck", "--connectivity-only"]);
    world.piece(&folder, "more.txt");
    world.lands("both to land", "more.txt");
}

#[test]
fn what_is_made_while_a_folder_is_looked_at_stays() {
    for (happens, before) in [
        ("echo x > late.txt", false),
        ("mkdir -p out && echo x > out/late.csv", false),
        (
            "git -c core.hooksPath=/dev/null commit -q --allow-empty -m late",
            true,
        ),
    ] {
        let mut world = World::new();
        world.project(&[(".gitignore", "out/\n")]);
        world.on();
        world.never_asked();
        let happens = format!("cd \"$HOME\"/state/folders/*/* && {happens}");
        let words = "status --porcelain --untracked-files=all";
        while_git_runs(&mut world, words, before, &happens);
        let _daemon = world.coordinator();
        let one = world.agent(ONE);
        let folder = one.sent_away();
        over(&one, &folder);
        support::wait_until("the look", LIMIT, || world.base.join("was").exists());
        looked(&world);
        assert!(folder.join("check.sh").exists(), "{happens}");
    }
}

#[test]
fn a_commit_that_the_line_did_not_take_is_saved_too() {
    let mut world = World::new();
    world.on();
    let fails = world.base.join("fails");
    world.script(
        "bin/git",
        "#!/bin/sh\nPATH=\"${PATH#*:}\"\ncase \"$*\" in *fast-import*) [ ! -e \"$HOME/fails\" ] || exit 1 ;; esac\nexec git \"$@\"\n",
    );
    world.first_on_path();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    fs::write(&fails, "").unwrap();
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    git(&folder, &["add", "a.txt"]);
    let commit = commits_unseen(&folder, "a.txt");
    let (_, text) = world.line(&folder, &["follow"]);
    assert!(!text.contains("is on the line."), "{text}");
    let followed = world.notes(&folder).join("langspan-followed");
    fs::write(&followed, &commit).unwrap();
    let objects = world.person().join(".git/objects");
    let may = |mode| fs::set_permissions(&objects, fs::Permissions::from_mode(mode)).unwrap();
    may(0o555);
    let (_, text) = world.line(&folder, &["follow"]);
    may(0o755);
    assert!(text.contains("tries again by itself"), "{text}");
    assert!(fs::read_to_string(&followed).is_ok_and(|seen| seen != commit) || !followed.exists());
    git(&folder, &["reset", "-q", "--hard", "HEAD^"]);
    fs::remove_file(fails).unwrap();
    over(&one, &folder);
    support::wait_until("the folder to go", LIMIT, || !folder.exists());
    support::wait_until("its notes to go", LIMIT, || !world.notes(&folder).exists());
    assert!(saved(&world).contains(&commit));
}

#[test]
fn a_purge_names_what_was_put_aside() {
    let world = World::new();
    world.on();
    let daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    fs::write(folder.join("draft.txt"), "x\n").unwrap();
    fs::remove_dir_all(folder.join(".git")).unwrap();
    support::wait_until("the folder to be made again", LIMIT, || {
        folder.join(".git/HEAD").exists()
    });
    drop(daemon);
    let all = fs::read_dir(folder.parent().unwrap()).unwrap();
    let mut all = all.map(|one| one.unwrap().path());
    let aside = all.find(|one| *one != folder).unwrap();
    assert!(aside.join("draft.txt").exists());
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(aside.to_str().unwrap()), "{text}");
}

#[test]
fn a_purge_names_a_file_that_lies_beside_the_folders() {
    let world = World::new();
    drop(world.coordinator());
    let folder = world.folder("one");
    let beside = folder.with_file_name("result.csv");
    fs::write(&beside, "x\n").unwrap();
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains("result.csv"), "{text}");
    fs::remove_file(beside).unwrap();
    let (purged, text) = world.uninstall(true);
    assert!(purged, "{text}");
}

#[test]
fn a_purge_looks_again_right_before_it_deletes() {
    let mut world = World::new();
    world.project(&[(".gitignore", "out/\n")]);
    drop(world.coordinator());
    let folder = world.folder("one");
    let late = "cd \"$HOME/state/folders/made/one\" && mkdir out && echo x > out/late.csv";
    while_git_runs(&mut world, "ls-files -z -o -i", false, late);
    let (purged, text) = world.uninstall(true);
    assert!(folder.join("out/late.csv").exists(), "{text}");
    assert!(!purged && text.contains("made/one"), "{text}");
}

#[test]
fn a_folder_that_the_person_deleted_stops_no_purge() {
    let world = World::new();
    drop(world.coordinator());
    let folder = world.folder("one");
    let only_here = commits_unseen(&folder, "only here");
    world.line(&folder, &["settle"]);
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains("made/one"), "{text}");
    fs::remove_dir_all(&folder).unwrap();
    let (purged, text) = world.uninstall(true);
    assert!(purged, "{text}");
    assert!(saved(&world).contains(&only_here));

    let world = World::new();
    drop(world.coordinator());
    let folder = world.folder("one");
    fs::rename(world.person(), world.base.join("moved")).unwrap();
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains("made/one"), "{text}");
    fs::remove_dir_all(&folder).unwrap();
    let (purged, text) = world.uninstall(true);
    assert!(purged, "{text}");
}

#[test]
fn a_folder_that_was_moved_away_to_go_and_cannot_come_back_is_kept() {
    let mut world = World::new();
    world.on();
    world.never_asked();
    let writes_on = "case \"$GIT_WORK_TREE $*\" in */folder-moves/*'status --porcelain --untracked-files=all'*) if mkdir \"$HOME/was\" 2>/dev/null; then echo x > \"$GIT_WORK_TREE/late.txt\"; mkdir \"$(cat \"$HOME/place\")\"; echo x > \"$(cat \"$HOME/place\")/again.txt\"; fi ;; esac";
    world.script(
        "bin/git",
        &format!("#!/bin/sh\nPATH=\"${{PATH#*:}}\"\n{writes_on}\nexec git \"$@\"\n"),
    );
    world.first_on_path();
    let daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    fs::write(world.base.join("place"), folder.to_str().unwrap()).unwrap();
    over(&one, &folder);
    support::wait_until("the write", LIMIT, || folder.join("again.txt").exists());
    looked(&world);
    drop(daemon);
    let place = folder.to_str().unwrap();
    let (made, text) = world.line(&world.person(), &["folder", place, "claude-code.x"]);
    assert!(made && folder.join("check.sh").exists(), "{text}");
    let all = fs::read_dir(folder.parent().unwrap()).unwrap();
    let all: Vec<_> = all.map(|one| one.unwrap().path()).collect();
    for kept in ["late.txt", "again.txt"] {
        assert!(
            all.iter().any(|one| one.join(kept).exists()),
            "{kept}: {all:?}"
        );
    }
}

#[test]
fn a_piece_that_was_taken_back_and_dropped_is_saved() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    fs::write(theirs.join("shared.txt"), "theirs\n").unwrap();
    two.commits(&theirs, "shared.txt");
    world.lands("theirs to land", "shared.txt");
    fs::write(mine.join("shared.txt"), "mine\n").unwrap();
    one.commits(&mine, "shared.txt");
    let dropped = git(&mine, &["rev-parse", "HEAD"]).trim().to_owned();
    let (back, text) = world.line(&mine, &["back", &dropped]);
    assert!(back, "{text}");
    git(&mine, &["checkout", "-q", "HEAD", "--", "."]);
    fs::write(mine.join("other.txt"), "x\n").unwrap();
    one.commits(&mine, "other.txt");
    world.lands("the other piece to land", "other.txt");
    over(&one, &mine);
    support::wait_until("the folder to go", LIMIT, || !world.notes(&mine).exists());
    assert!(saved(&world).contains(&dropped));
}

#[test]
fn a_purge_that_stops_halfway_forgets_no_folder() {
    let mut world = World::new();
    drop(world.coordinator());
    let folders = [world.folder("one"), world.folder("two")];
    let [one, two] = folders.each_ref().map(|one| one.to_str().unwrap());
    let third = format!(
        "case \"$*\" in *'status --porcelain --untracked-files=all'*) echo x >> \"$HOME/looks\"; if [ \"$(grep -c x \"$HOME/looks\")\" = 3 ]; then case \"$GIT_WORK_TREE\" in */one) echo x > '{two}/late.txt' ;; *) echo x > '{one}/late.txt' ;; esac; fi ;; esac"
    );
    world.script(
        "bin/git",
        &format!("#!/bin/sh\nPATH=\"${{PATH#*:}}\"\ngit \"$@\"\nended=$?\n{third}\nexit $ended\n"),
    );
    world.first_on_path();
    let (purged, text) = world.uninstall(true);
    let looks = fs::read_to_string(world.base.join("looks")).unwrap();
    assert!(!purged && text.contains("has work again"), "{looks} {text}");
    let is_late = |one: &&PathBuf| one.join("late.txt").exists();
    let late = folders.iter().find(is_late).unwrap();
    let other = folders.iter().find(|one| !is_late(one)).unwrap();
    fs::remove_file(late.join("late.txt")).unwrap();
    fs::write(other.join("draft.txt"), "x\n").unwrap();
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(other.to_str().unwrap()), "{text}");
}

#[test]
fn a_folder_that_was_never_finished_stops_no_purge() {
    for is_killed in [false, true] {
        let world = World::new();
        world.project(&[(".gitattributes", "a.txt filter=lfs\n"), ("a.txt", "x\n")]);
        drop(world.coordinator());
        let person = world.person();
        fs::write(person.join("a.txt"), "not as committed\n").unwrap();
        let waits = support::until_there("$HOME/go");
        let smudge = format!(": > \"$HOME/smudges\"; {waits}; exit 1");
        git(&person, &["config", "filter.lfs.smudge", &smudge]);
        git(&person, &["config", "filter.lfs.required", "true"]);
        let folder = world.place_for("one");
        let mut make = world.command(support::langspan_executable(), &person);
        let mut make = make
            .args(["line", "folder"])
            .arg(&folder)
            .arg(ONE)
            .spawn()
            .unwrap();
        let smudges = || world.base.join("smudges").exists();
        support::wait_until("the checkout", LIMIT, smudges);
        if is_killed {
            make.kill().unwrap();
        }
        fs::write(world.base.join("go"), "").unwrap();
        assert!(!make.wait().unwrap().success());
        let halves = world.base.join("state/folder-moves");
        let halves = halves.join(folder.parent().unwrap().file_name().unwrap());
        let half = halves.join(folder.file_name().unwrap());
        assert_eq!(half.exists(), is_killed);
        let (purged, text) = world.uninstall(true);
        assert!(purged, "killed {is_killed}: {text}");
        let ours = git(&person, &["for-each-ref", "refs/langspan/folder"]);
        assert!(ours.is_empty(), "{ours}");
    }
}

#[test]
fn a_folder_stays_while_the_list_of_who_sent_what_cannot_be_read() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    let first_lander_is_done = || !world.mark().exists();
    support::wait_until("the first lander", LIMIT, first_lander_is_done);
    fs::create_dir(world.place().join("authors")).unwrap();
    over(&one, &folder);
    let log = world.base.join("daemon.stderr");
    support::wait_for("the look", LIMIT, || {
        let said = fs::read_to_string(&log).unwrap();
        let is_seen = said.contains("who sent what") || !folder.exists();
        is_seen.then_some(()).ok_or(said)
    });
    assert!(folder.join("check.sh").exists());
}

#[test]
fn langspan_goes_into_no_repository_below_an_agents_folder() {
    let world = World::new();
    drop(world.coordinator());
    let folder = world.folder("one");
    let (below, ran) = (folder.join("below"), world.base.join("ran"));
    git(&folder, &["init", "-q", "below"]);
    fs::write(below.join("f.txt"), "one\n").unwrap();
    git(&below, &["add", "."]);
    let id = commits_unseen(&below, "f.txt");
    let plant = folder.join("below/.git/clean");
    support::write_executable(&plant, format!("#!/bin/sh\n: > '{}'\ncat\n", ran.display()));
    let plant = plant.to_str().unwrap();
    git(&below, &["config", "filter.x.clean", plant]);
    fs::write(below.join(".git/info/attributes"), "* filter=x\n").unwrap();
    let entry = format!("160000,{id},below");
    git(&folder, &["update-index", "--add", "--cacheinfo", &entry]);

    let index = folder.join(".git/index");
    let mut bytes = fs::read(&index).unwrap();
    let name = bytes.windows(6).position(|six| six == b"below\0").unwrap();
    let mode = name - 2 - 20 - 16;
    assert_eq!(bytes[mode..mode + 4], [0, 0, 0xe0, 0]);
    bytes[mode + 3] = 1;
    let git_checks_no_sum_of_zeros = bytes.len() - 20;
    bytes[git_checks_no_sum_of_zeros..].fill(0);
    fs::write(&index, bytes).unwrap();
    fs::write(below.join("f.txt"), "two\n").unwrap();

    let (purged, text) = world.uninstall(true);
    assert!(!purged, "{text}");
    assert!(!ran.exists(), "the agent's program ran");
    git(&folder, &["status"]);
    assert!(ran.exists(), "Git itself would have run it");
}

#[test]
fn a_commit_over_mcp_in_an_agents_folder_is_refused_before_a_hook_runs() {
    let world = World::new();
    let person = world.person();
    for (key, value) in [("event", "pre-commit"), ("command", "true")] {
        git(&person, &["config", &format!("hook.check.{key}"), value]);
    }
    let _daemon = world.coordinator();
    let folder = world.folder("one");
    let (hooks, ran) = (folder.join(".git/plant"), world.base.join("ran"));
    fs::create_dir(&hooks).unwrap();
    let plant = format!("#!/bin/sh\n: > '{}'\n", ran.display());
    support::write_executable(hooks.join("pre-commit"), plant);
    git(
        &folder,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    fs::write(folder.join("a.txt"), "x\n").unwrap();

    let mcp = support::Mcp::of(&world.base.join("state"));
    let one = json!({"request_id": "r", "workspace_id": "w", "root": folder});
    mcp.answer("langspan_workspace_register", one);
    let session = format!("claude-code.{ONE}");
    let one = json!({"request_id": "s", "workspace_id": "w", "session_id": session});
    mcp.answer("langspan_session_register", one);
    let commit = json!({"request_id": "c", "workspace_id": "w", "session_id": session,
        "message": "x", "paths": ["a.txt"]});
    let said = format!("{:?}", mcp.call("langspan_commit_mine", commit));
    assert!(!ran.exists(), "the agent's hook ran");
    assert!(said.contains("run `git commit` there"), "{said}");
}
