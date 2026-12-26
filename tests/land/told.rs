#![cfg(unix)]

use crate::{
    folder_follows::while_git_runs,
    line_by_itself::{Agent, LIMIT},
    own_folders::World,
    support::{self, Owned, git},
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";
const THREE: &str = "0c0c0c0c-3333-4333-8333-000000000003";

fn begins() -> (World, Owned) {
    let world = World::new();
    world.on();
    let daemon = world.coordinator();
    (world, daemon)
}

const HERE: &str = "Read here as you like, but make every change in your own folder: ";

fn announced(agent: &Agent) -> PathBuf {
    assert_eq!(agent.told.matches(HERE).count(), 1, "{}", agent.told);
    let line = agent
        .told
        .lines()
        .find(|line| line.starts_with(HERE))
        .unwrap();
    assert!(line.len() <= 300);
    line[HERE.len()..]
        .strip_suffix(". `git commit` there is all.")
        .unwrap()
        .into()
}

fn first_write(agent: &Agent) -> PathBuf {
    let folder = announced(agent);
    assert!(!folder.exists());
    let told = agent.write(&folder.join("first.txt"), "mine\n").unwrap();
    assert!(!told.contains(HERE));
    assert!(folder.join("check.sh").exists());
    assert_eq!(
        fs::read_to_string(folder.join("first.txt")).unwrap(),
        "mine\n"
    );
    folder
}

fn prompt(agent: &Agent) -> String {
    let reply = agent.event_with(
        "UserPromptSubmit",
        &agent.world.person(),
        ("", &json!({})),
        &json!({"prompt": "write first.txt"}),
    );
    reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn announced_folder_with_relative_state_from_outside_the_checkout() {
    let world = World::new();
    world.on();
    let folder = announced(&world.agent(ONE));
    let mut hook = world.command(support::langspan_executable(), &world.base);
    hook.args([
        "hook",
        "claude-code",
        "--state-dir",
        "state",
        "--budget-ms",
        "4000",
    ]);
    let event = json!({
        "session_id": ONE, "cwd": world.person(), "hook_event_name": "PreToolUse",
        "tool_name": "Write", "tool_use_id": "first",
        "tool_input": {"file_path": folder.join("first.txt"), "content": "x"}
    });
    let output = support::hook_output(&mut hook, &event);
    assert!(folder.join("check.sh").exists(), "{output:?}");
}

#[test]
fn announced_folder_matches_a_derived_session() {
    let world = World::new();
    world.on();
    first_write(&world.agent(&format!("{ONE}.w1234abcd")));
}

#[test]
fn announced_folder_is_made_where_something_else_was_left() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = announced(&agent);
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("left"), "kept").unwrap();
    agent
        .runs(&format!("cd {} && echo x > first.txt", folder.display()))
        .unwrap();
    assert!(folder.join("check.sh").exists() && !folder.join("left").exists());
    let all = fs::read_dir(folder.parent().unwrap()).unwrap().flatten();
    let kept = all.filter(|one| one.path().join("left").exists()).count();
    assert_eq!(kept, 1);
}

#[test]
fn announced_folder_reports_a_recent_failure() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = announced(&agent);
    let name = folder.file_name().unwrap().to_str().unwrap();
    fs::write(world.own_place().join(format!("{name}.failed")), "no space").unwrap();
    let input = json!({"file_path": folder.join("first.txt"), "content": "x"});
    let reply = agent.event("PreToolUse", &world.person(), "Write", &input);
    let output = &reply["hookSpecificOutput"];
    assert_eq!(output["permissionDecision"], "deny");
    let reason = output["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains("cannot be made") && reason.contains("no space"));
}

#[test]
fn announced_folder_before_landing_consent() {
    let world = World::new();
    world.on();
    world.never_asked();
    let agent = world.agent(ONE);
    assert!(!prompt(&agent).contains(HERE));
    let folder = first_write(&agent);
    let said = agent.commits(&folder, "first.txt");
    assert!(said.contains("wait locally"), "{said}");
    assert_eq!(world.on_main(), ["base"]);
}

#[test]
fn announced_folder_at_the_first_prompt_after_setup() {
    let world = World::new();
    let mut agent = world.agent(ONE);
    assert!(!agent.told.contains(HERE));
    world.on();
    agent.told = prompt(&agent);
    assert!(!prompt(&agent).contains(HERE));
    first_write(&agent);
}

#[test]
fn announced_folder_is_remembered_after_a_checkout_refusal() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = announced(&agent);
    assert_eq!(agent.sent_away(), folder);
    fs::remove_dir_all(folder).unwrap();
    assert!(!prompt(&agent).contains(HERE));
}

#[test]
fn announced_folder_waits_while_off() {
    for off in [&["off"][..], &["off", "everywhere"]] {
        let world = World::new();
        world.on();
        assert!(world.line(&world.person(), off).0);
        let mut agent = world.agent(ONE);
        assert!(!agent.told.contains(HERE));
        assert!(!prompt(&agent).contains(HERE));
        if off.len() == 2 {
            assert!(world.line(&world.person(), &["on", "everywhere"]).0);
        } else {
            world.on();
        }
        agent.told = prompt(&agent);
        announced(&agent);
    }
}

#[test]
fn announced_folder_is_made_for_the_first_write_and_the_commit_lands() {
    let (world, _daemon) = begins();
    let agent = world.agent(ONE);
    let folder = first_write(&agent);
    agent.commits(&folder, "first.txt");
    world.lands("first write lands", "first.txt");
    let shell = world.agent(TWO);
    let folder = announced(&shell);
    assert!(!folder.exists());
    let command = format!("cd {} && echo shell > second.txt", folder.display());
    shell.runs(&command).unwrap();
    assert!(folder.join("check.sh").exists());
    assert!(
        world
            .command("sh", &world.person())
            .args(["-c", &command])
            .status()
            .unwrap()
            .success()
    );
    shell.commits(&folder, "second.txt");
    world.lands("shell write lands", "second.txt");
}

#[test]
fn announced_folder_is_made_before_cd_or_redirection() {
    let world = World::new();
    world.on();
    for id in [ONE, TWO] {
        let agent = world.agent(id);
        let folder = announced(&agent);
        assert!(!folder.exists());
        let path = folder.display();
        let command = if id == ONE {
            format!("cd {path} && echo x > first.txt")
        } else {
            format!("echo x > {path}/first.txt")
        };
        agent.runs(&command).unwrap();
        assert!(folder.join("check.sh").exists());
        assert!(
            world
                .command("sh", &world.person())
                .args(["-c", &command])
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(fs::read_to_string(folder.join("first.txt")).unwrap(), "x\n");
    }
}

#[test]
fn announced_folder_is_withheld_when_the_project_directory_is_blocked() {
    let world = World::new();
    world.on();
    let folder = announced(&world.agent(ONE));
    fs::rename(folder.parent().unwrap(), world.base.join("moved")).unwrap();
    fs::write(folder.parent().unwrap(), "occupied").unwrap();
    assert!(!world.agent(TWO).told.contains(HERE));
}

#[test]
fn announced_folder_is_ready_for_a_standalone_cd() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = announced(&agent);
    agent.runs(&format!("cd \"{}\"", folder.display())).unwrap();
    assert!(folder.join("check.sh").exists());
}

#[test]
fn announced_folder_matches_the_refusal_and_is_only_told_where_needed() {
    let world = World::new();
    assert!(!world.agent(ONE).told.contains(HERE));
    world.on();
    first_write(&world.agent(ONE));
    let agent = world.agent(TWO);
    let folder = announced(&agent);
    assert!(!folder.exists());
    assert_eq!(agent.sent_away(), folder);
    assert!(
        !world
            .agent_that_starts(("claude-code", TWO), &folder)
            .told
            .contains(HERE)
    );
    assert_eq!(announced(&world.agent(TWO)), folder);
    git(&world.person(), &["checkout", "-qb", "topic"]);
    assert!(!world.agent(THREE).told.contains(HERE));
    git(&world.person(), &["checkout", "-q", "main"]);
    assert!(world.line(&world.person(), &["off"]).0);
    assert!(!world.agent(THREE).told.contains(HERE));
}

fn commits(folder: &Path, file: &str, text: &str) {
    fs::write(folder.join(file), text).unwrap();
    git(folder, &["add", file]);
    git(folder, &["commit", "-qm", file]);
}

#[test]
fn a_commit_lands_by_itself_and_its_session_hears() {
    let (world, _daemon) = begins();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    agent.write(&folder.join("a.txt"), "a\n").unwrap();
    commits(&folder, "a.txt", "a\n");
    world.lands("the commit to land", "a.txt");
    agent.hears(&folder, "is on the line.");
}

#[test]
fn a_clash_that_nobody_read_is_told_to_the_session() {
    let (world, _daemon) = begins();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let (first, second) = (one.sent_away(), two.sent_away());
    world.during("sleep 5\n");
    fs::write(first.join("shared.txt"), "one\nfirst\nthree\n").unwrap();
    world.commit(&first, "shared.txt", "first");
    commits(&second, "shared.txt", "one\nsecond\nthree\n");
    let own = git(&second, &["rev-parse", "HEAD"]);
    two.hears(&second, &format!("langspan line back {}", own.trim()));
    assert_eq!(git(&second, &["rev-parse", "HEAD"]), own);
}

#[test]
fn what_nobody_could_be_told_is_told_once_the_coordinator_is_back() {
    let (world, daemon) = begins();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    drop(daemon);
    fs::write(folder.join("shared.txt"), "one\nmine\nthree\n").unwrap();
    let other = world.folder("other");
    fs::write(other.join("shared.txt"), "one\nother\nthree\n").unwrap();
    world.commit(&other, "shared.txt", "other");
    let said = world.commit(&folder, "shared.txt", "mine");
    assert!(said.contains("clashes with"), "{said}");
    let untold = world.notes(&folder).join("langspan-untold");
    let kept = fs::read_to_string(&untold).unwrap();
    fs::write(&untold, kept + "langspan: and this\n").unwrap();

    let _daemon = world.coordinator();
    agent.hears(&folder, "clashes with");
    support::wait_until("nothing to be left", LIMIT, || !untold.exists());
}

#[test]
fn what_an_agent_only_looks_at_moves_nothing() {
    let (world, _daemon) = begins();
    let person = world.person();
    git(&person, &["tag", "old"]);
    git(&person, &["commit", "-q", "--allow-empty", "-m", "newer"]);
    git(&person, &["push", "-q", "origin", "main"]);
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    git(&folder, &["checkout", "-q", "old"]);
    let old = git(&folder, &["rev-parse", "HEAD"]);
    let followed = world.notes(&folder).join("langspan-followed");
    support::wait_until("the coordinator to look", LIMIT, || {
        fs::read_to_string(&followed).unwrap() == old.trim()
    });
    assert_eq!(git(&folder, &["rev-parse", "HEAD"]), old);
}

#[test]
fn no_agent_writes_in_the_folder_of_another() {
    let (world, _daemon) = begins();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let theirs = one.sent_away();
    let is_sent_away = |refusal: String| {
        assert!(refusal.contains("another session's"), "{refusal}");
        let own = two.sent_away_in(&refusal);
        assert!(own != theirs, "{refusal}");
    };
    is_sent_away(two.write(&theirs.join("a.txt"), "x\n").unwrap_err());
    let command = format!("cd {} && git commit -am x", theirs.display());
    is_sent_away(two.runs(&command).unwrap_err());
    one.write(&theirs.join("a.txt"), "x\n").unwrap();

    one.event("SessionEnd", &world.person(), "", &json!({}));
    let ended = world.notes(&theirs).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    two.write(&theirs.join("b.txt"), "x\n").unwrap();
    commits(&theirs, "b.txt", "x\n");
    world.lands("the piece to land", "b.txt");
    let waiting = world.place().join("waiting");
    support::wait_until("the lander to rest", LIMIT, || !waiting.exists());
    git(&theirs, &["read-tree", "HEAD"]);
    let three = world.agent(THREE);
    let gone = three.sent_away();
    three.event("SessionEnd", &world.person(), "", &json!({}));
    support::wait_until("the look at ended sessions", LIMIT, || !gone.exists());
    assert!(
        theirs.join("check.sh").exists(),
        "it is the second one's now"
    );
    let session = fs::read_to_string(world.notes(&theirs).join("langspan-session")).unwrap();
    assert_eq!(session.trim(), format!("claude-code.{TWO}"));
    assert!(!ended.exists());
}

fn refused(agent: &Agent) -> String {
    let file = agent.world.person().join("mine.txt");
    agent.write(&file, "x\n").unwrap_err()
}

#[test]
fn an_agent_hears_where_its_folder_begins_and_what_is_not_there() {
    let (world, _daemon) = begins();
    let person = world.person();
    let tip = git(&person, &["rev-parse", "--short=7", "HEAD"]);
    let refusal = refused(&world.agent(ONE));
    let begins = format!("It began at {} \"base\"", tip.trim());
    assert!(refusal.contains(&begins), "{refusal}");
    assert!(!refusal.contains("not committed"), "{refusal}");

    fs::write(person.join("shared.txt"), "unsaved\n").unwrap();
    fs::write(person.join("new.txt"), "unsaved\n").unwrap();
    let refusal = refused(&world.agent(TWO));
    let without = format!(
        "without what is not committed in {}: 2 files, such as shared.txt, new.txt. What you wrote there stays there;",
        fs::canonicalize(person).unwrap().display()
    );
    assert!(refusal.contains(&without), "{refusal}");
}

#[test]
fn on_a_branch_that_does_not_land_agents_work_in_turns_in_the_checkout() {
    let (world, _daemon) = begins();
    let person = world.person();
    git(&person, &["checkout", "-q", "-b", "topic"]);
    let one = world.agent(ONE);
    let refusal = refused(&one);
    let why = "this checkout is on topic, not on main: what you commit stays here.";
    assert!(refusal.contains(why), "{refusal}");
    one.write(&person.join("mine.txt"), "x\n").unwrap();
    let waits = refused(&world.agent(TWO));
    assert!(waits.contains("claude-code.0a0a0a0a"), "{waits}");
    one.commits(&person, "mine.txt");
    assert_eq!(world.on_main(), ["base"]);

    git(&person, &["checkout", "-q", "main"]);
    world.agent(TWO).sent_away();
}

#[test]
fn a_folder_that_could_not_be_made_in_time_is_not_waited_for() {
    let (world, _daemon) = begins();
    let person = world.person();
    support::write_executable(
        person.join(".git/hooks/post-checkout"),
        format!(
            "#!/bin/sh\n{}\necho no network >&2\nexit 1\n",
            support::until_there("$HOME/go")
        ),
    );
    let agent = world.agent(ONE);
    let refusal = refused(&agent);
    assert!(refusal.contains("is being made"), "{refusal}");
    fs::write(world.base.join("go"), "").unwrap();
    let mut told = String::new();
    support::wait_until("the agent to hear why", LIMIT, || {
        told = refused(&agent);
        !told.contains("is being made")
    });
    assert!(
        told.contains("cannot be made") && told.contains("no network"),
        "{told}"
    );
    agent.write(&person.join("mine.txt"), "x\n").unwrap();
}

#[test]
fn a_folder_that_somebody_deleted_is_made_again() {
    let (world, _daemon) = begins();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    fs::remove_dir_all(&folder).unwrap();
    let is_there = || folder.join(".git/HEAD").exists();
    support::wait_until("the folder to be there again", LIMIT, is_there);
    agent.hears(&folder, "was gone and is made again.");
    agent.write(&folder.join("a.txt"), "x\n").unwrap();
    world.piece(&folder, "a.txt");
    world.lands("the piece to land", "a.txt");

    fs::remove_dir_all(folder.join(".git")).unwrap();
    fs::write(folder.join("b.txt"), "written meanwhile\n").unwrap();
    support::wait_until("the folder to be there again", LIMIT, is_there);
    let all = fs::read_dir(folder.parent().unwrap()).unwrap();
    let mut all = all.map(|one| one.unwrap().path().join("b.txt"));
    let kept: PathBuf = all.find(|one| one.exists()).unwrap();
    assert_eq!(fs::read_to_string(&kept).unwrap(), "written meanwhile\n");
    agent.hears(
        &folder,
        kept.parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap(),
    );
}

#[test]
fn an_agent_hears_that_the_persons_repository_was_moved() {
    let (world, _daemon) = begins();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    let person = fs::canonicalize(world.person()).unwrap();
    fs::rename(&person, world.base.join("moved")).unwrap();
    let write = json!({"file_path": folder.join("a.txt"), "content": "x\n"});
    let said = agent
        .event("PreToolUse", &folder, "Write", &write)
        .to_string();
    let gone = format!("repository is not at {} any more", person.display());
    assert!(
        said.contains(&gone) && said.contains("tell the person"),
        "{said}"
    );
}

#[test]
fn a_newer_main_that_an_agent_pulls_is_not_its_own_work() {
    let (world, _daemon) = begins();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    git(&world.base, &["clone", "-q", "hub", "colleague"]);
    let colleague = world.base.join("colleague");
    let who = [
        "-c",
        "user.name=Else",
        "-c",
        "user.email=else@example.invalid",
    ];
    let commit = ["commit", "-q", "--allow-empty", "-m", "a colleague's"];
    git(&colleague, &[&who[..], &commit].concat());
    git(&colleague, &["push", "-q", "origin", "main"]);
    let hub = world.base.join("hub");
    let pull = ["pull", "-q", "--ff-only", hub.to_str().unwrap(), "main"];
    git(&folder, &pull);
    fs::write(folder.join("a.txt"), "a\n").unwrap();
    world.commit(&folder, "a.txt", "a.txt");
    world.lands("the piece to land", "a.txt");
    assert_eq!(world.on_main(), ["a.txt", "a colleague's", "base"]);
}

#[test]
fn a_new_session_does_not_lift_the_stop_after_a_refused_push() {
    let world = World::new();
    support::write_executable(
        world.base.join("hub/hooks/pre-receive"),
        "#!/bin/sh\necho 'GH006: Protected branch update failed' >&2\nexit 1\n",
    );
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    world.piece(&folder, "a.txt");
    let refused = world.place().join("refused");
    support::wait_until("the push to be refused", LIMIT, || refused.exists());
    world.line(&folder, &["start"]);
    agent.event("SessionStart", &folder, "", &json!({}));
    assert!(refused.exists());
    assert_eq!(
        fs::read_dir(world.base.join("state/line")).unwrap().count(),
        1
    );
}

const AS_LEFTHOOK_WRITES_IT: &str = r#"#!/bin/sh
dir="$(git rev-parse --show-toplevel)"
if test -f "$dir/node_modules/lefthook/bin/index.js"
then
  "$dir/node_modules/lefthook/bin/index.js" "$@"
else
  echo "Can't find lefthook in PATH"
fi
"#;

#[test]
fn an_agent_hears_that_the_commit_checks_need_packages() {
    let (world, _daemon) = begins();
    let person = world.person();
    support::write_executable(person.join(".git/hooks/pre-commit"), AS_LEFTHOOK_WRITES_IT);
    let one = refused(&world.agent(ONE));
    assert!(!one.contains("node_modules"), "{one}");
    let program = person.join("node_modules/lefthook/bin/index.js");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    support::write_executable(program, "#!/bin/sh\nexit 1\n");
    let two = refused(&world.agent(TWO));
    let missing = "need node_modules, which is missing: install the packages before you commit";
    assert!(two.contains(missing), "{two}");
}

#[test]
fn a_commit_made_while_the_one_before_goes_on_the_line_lands_too() {
    let mut world = World::new();
    world.on();
    let late = "cd \"$HOME\"/state/folders/*/* && echo x > late.txt && git add late.txt && git -c core.hooksPath=/dev/null commit -q -m late";
    while_git_runs(&mut world, "fast-import", true, late);
    let _daemon = world.coordinator();
    let folder = world.agent(ONE).sent_away();
    commits(&folder, "a.txt", "a\n");
    world.lands("the first", "a.txt");
    assert!(world.base.join("was").exists());
    world.lands("the one made meanwhile", "late");
}

#[test]
fn what_went_wrong_once_is_tried_again_and_told_once() {
    let mut world = World::new();
    world.on();
    world.script(
        "bin/git",
        "#!/bin/sh\nPATH=\"${PATH#*:}\"\ncase \"$*\" in *'rev-list --first-parent'*) [ ! -e \"$HOME/fails\" ] || { echo x >> \"$HOME/fails\"; exit 1; } ;; esac\nexec git \"$@\"\n",
    );
    world.first_on_path();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    let fails = world.base.join("fails");
    fs::write(&fails, "").unwrap();
    commits(&folder, "a.txt", "a\n");
    agent.hears(&folder, "LangSpan tries again by itself");
    support::wait_until("another try", LIMIT, || {
        fs::read_to_string(&fails).unwrap().lines().count() > 1
    });
    fs::remove_file(fails).unwrap();
    world.lands("the commit to land by itself", "a.txt");
    let again = agent.next_call(&folder);
    assert!(!again.contains("not on the line"), "{again}");
}

#[test]
fn an_agent_hears_after_line_off_that_its_commit_stays() {
    let (world, _daemon) = begins();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    assert!(world.line(&world.person(), &["off"]).0);
    let commit = json!({"command": "git add . && git commit -m x"});
    let hears = |file: &str| {
        commits(&folder, file, "x\n");
        let after = || agent.event("PostToolUse", &folder, "Bash", &commit);
        (after().to_string(), after().to_string())
    };
    for file in ["a.txt", "b.txt"] {
        let (first, second) = hears(file);
        let stays = "langspan line land";
        assert!(first.contains(stays), "{file}: {first}");
        assert!(!second.contains(stays), "{file}: {second}");
    }
    world.on();
    world.lands("both to land", "a.txt");
}

#[test]
fn agents_get_folders_and_take_turns_where_git_keeps_its_refs_in_tables() {
    let (world, _daemon) = begins();
    let person = world.person();
    git(&person, &["refs", "migrate", "--ref-format=reftable"]);
    let folder = world.agent(ONE).sent_away();
    commits(&folder, "a.txt", "a\n");
    world.lands("the commit to land", "a.txt");

    git(&person, &["checkout", "-q", "-b", "topic"]);
    let (two, three) = (world.agent(TWO), world.agent(THREE));
    let refusal = refused(&two);
    assert!(refusal.contains("is on topic, not on main"), "{refusal}");
    two.write(&person.join("mine.txt"), "x\n").unwrap();
    assert!(refused(&three).contains("claude-code.0b0b0b0b"));
    two.commits(&person, "mine.txt");
    let refusal = refused(&three);
    assert!(refusal.contains("cannot be made"), "{refusal}");
    three.write(&person.join("mine.txt"), "y\n").unwrap();
}

#[test]
fn a_session_that_no_hook_ran_for_in_its_folder_hears_there_too() {
    let (world, _daemon) = begins();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    commits(&folder, "bad.txt", "BROKEN\n");
    let authors = world.place().join("authors");
    support::wait_until("the check to be told", LIMIT, || {
        fs::read_to_string(&authors).is_ok_and(|all| all.contains("told"))
    });
    agent.hears(&folder, "langspan line back ");
}

fn without_folders(world: &World) -> Owned {
    let person = world.person();
    git(&world.base, &["clone", "-q", "hub", "lib"]);
    let lib = world.base.join("lib");
    git(
        &person,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            lib.to_str().unwrap(),
            "lib",
        ],
    );
    git(&person, &["commit", "-qm", "lib"]);
    local_start(world)
}

fn local_start(world: &World) -> Owned {
    world.never_asked();
    fs::write(world.base.join("state/landing-agreed"), "").unwrap();
    let daemon = world.coordinator();
    let (started, why) = world.line(&world.person(), &["start"]);
    assert!(!started && world.place().join("not-on").exists(), "{why}");
    daemon
}

#[test]
fn checkout_turn_submodule_and_stop_with_unsaved_work() {
    let world = World::new();
    let _daemon = without_folders(&world);
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let person = world.person();
    two.runs("ls").unwrap();
    let why = refused(&one);
    assert!(why.contains("submodules"), "{why}");
    one.write(&person.join("mine.txt"), "mine\n").unwrap();
    two.runs("cat mine.txt").unwrap();
    let waits = two.runs("echo x > other.txt").unwrap_err();
    assert!(waits.contains("claude-code.0a0a0a0a"), "{waits}");
    one.event("Stop", &person, "", &json!({}));
    two.write(&person.join("other.txt"), "other\n").unwrap();
    assert_eq!(
        fs::read_to_string(person.join("mine.txt")).unwrap(),
        "mine\n"
    );
    assert!(refused(&one).contains("claude-code.0b0b0b0b"));
    two.event("SessionEnd", &person, "", &json!({}));
    one.write(&person.join("after.txt"), "after\n").unwrap();
}

#[test]
fn checkout_turn_first_commit_starts_folders() {
    let world = World::new();
    let person = world.person();
    fs::rename(&person, world.base.join("old")).unwrap();
    git(&world.base, &["init", "-q", "-b", "main", "person"]);
    crate::own_folders::developer(&person);
    let _daemon = local_start(&world);
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    assert!(refused(&one).contains("cannot be made"));
    one.write(&person.join("check.sh"), "exit 0\n").unwrap();
    assert!(refused(&two).contains("claude-code.0a0a0a0a"));
    one.commits(&person, "check.sh");
    let why = refused(&two);
    assert!(
        why.contains("being made") || why.contains("ready:"),
        "{why}"
    );
    support::wait_until("folders after the first commit", LIMIT, || world.is_on());
    two.sent_away();
}

#[test]
fn checkout_turn_passes_to_one_child_at_a_time() {
    use crate::shared_clones::subagent;
    let world = World::new();
    let _daemon = without_folders(&world);
    let parent = world.agent(ONE);
    assert!(refused(&parent).contains("submodules"));
    let child = |id: &str, event: &str| {
        let input = json!({"file_path": world.person().join(id), "content": "x"});
        subagent(&parent, id, event, "Write", &input)
    };
    for id in ["first", "second"] {
        child(id, "SubagentStart");
    }
    assert!(!child("first", "PreToolUse").contains("Wait for your turn"));
    assert!(child("second", "PreToolUse").contains("Wait for your turn"));
    assert!(refused(&parent).contains("Wait for your turn"));
    child("first", "SubagentStop");
    parent.write(&world.person().join("parent"), "p").unwrap();
    assert!(!child("second", "PreToolUse").contains("Wait for your turn"));
    assert!(refused(&parent).contains("Wait for your turn"));
}

#[test]
fn checkout_turn_ends_when_the_host_is_killed() {
    let world = World::new();
    let _daemon = without_folders(&world);
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    assert!(refused(&one).contains("submodules"));
    one.write(&world.person().join("one"), "one").unwrap();
    let mut host =
        Owned::spawn(std::process::Command::new("cat").stdin(std::process::Stdio::piped()));
    let mut attach = world.command(support::langspan_executable(), &world.person());
    let result = attach
        .args([
            "session",
            "attach-pid",
            &format!("claude-code.{ONE}"),
            &host.id().to_string(),
            "--request-id",
            "attach-host",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(refused(&two).contains("claude-code.0a0a0a0a"));
    host.stop();
    support::wait_until("the coordinator to release the dead writer", LIMIT, || {
        two.write(&world.person().join("two"), "two").is_ok()
    });
}

#[test]
fn checkout_turn_leaves_a_worktree_of_the_person_alone() {
    let world = World::new();
    let _daemon = without_folders(&world);
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    assert!(refused(&one).contains("submodules"));
    one.write(&world.person().join("one"), "one").unwrap();
    let beside = world.base.join("beside");
    let add = ["worktree", "add", "-q", "-b", "topic"];
    git(
        &world.person(),
        &[&add[..], &[beside.to_str().unwrap()]].concat(),
    );
    two.write(&beside.join("two"), "two").unwrap();
    two.runs(&format!("cd {} && echo x > three", beside.display()))
        .unwrap();
    two.commits(&beside, "two");
}
