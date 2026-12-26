#![cfg(unix)]

use super::line_by_itself::{Agent, LIMIT};
use super::own_folders::{World, said};
use super::shared_clones::{subagent, subagents_folder};
use crate::support::{
    self, git,
    older::{self, DAEMON, Older},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, SystemTime},
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const OFF_THE_LINE: &str = "fails the check and is off the line.";

impl World {
    fn lands_alone(&self) -> (bool, String) {
        said(&mut self.lander())
    }

    fn a_bad_piece_of(&self, agent: &Agent, folder: &Path) -> String {
        agent.write(&folder.join("bad.txt"), "BROKEN\n").unwrap();
        let said = agent.commits(folder, "bad.txt");
        assert!(said.contains("is on the line."), "{said}");
        said
    }
}

impl Agent<'_> {
    pub(crate) fn hears(&self, at: &Path, what: &str) {
        self.hears_after(String::new(), at, what);
    }

    fn hears_after(&self, mut told: String, at: &Path, what: &str) {
        support::wait_for(what, LIMIT, || {
            told += &self.next_call(at);
            let heard = told.contains(what).then_some(());
            heard.ok_or_else(|| told.clone() + &self.world.lander_said())
        });
        assert_eq!(told.matches(what).count(), 1, "{told}");
    }

    fn hears_no_more_of(&self, at: &Path, what: &str) {
        let told = self.next_call(at) + &self.next_call(at);
        assert!(!told.contains(what), "{told}");
    }
}

#[test]
fn a_piece_whose_check_gives_no_result_does_not_hold_the_good_ones() {
    let world = World::new();
    let folder = world.folder("one");
    for file in ["a.txt", "hangs.txt", "c.txt"] {
        world.piece(&folder, file);
    }
    world.during("[ ! -e hangs.txt ] || kill -9 $$\n");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed && text.contains("gave no result"), "{text}");
    assert_eq!(world.on_main(), ["c.txt", "a.txt", "base"], "{text}");
    assert!(!world.has("hangs.txt"), "{text}");
}

#[test]
fn bad_pieces_in_a_row_do_not_hold_the_good_one_behind_them() {
    let world = World::new();
    let folder = world.folder("one");
    for file in ["bad-a.txt", "bad-b.txt", "good.txt"] {
        world.piece(&folder, file);
    }
    world.during("if ls bad-*.txt; then echo 'error: broken'; exit 1; fi\n");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed, "{text}");
    assert_eq!(text.matches("is taken out").count(), 2, "{text}");
    assert_eq!(world.on_main(), ["good.txt", "base"]);
}

#[test]
fn the_parent_hears_once_when_a_subagent_ends_during_the_check() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let parent = world.agent(ONE);
    subagent(&parent, "worker", "SubagentStart", "", &json!({}));
    let folder = subagents_folder(&parent, "worker");
    world.holds_the_check();
    fs::write(folder.join("bad.txt"), "BROKEN\n").unwrap();
    world.commit(&folder, "bad.txt", "worker change");
    support::wait_until("the check to run", LIMIT, || world.base.join("at").exists());
    let notes = world.place().join("authors");
    let sent = fs::read_to_string(&notes).unwrap();
    assert!(
        sent.contains(&format!("claude-code.{ONE}.worker")),
        "{sent}"
    );
    let held = parent.event_with(
        "SubagentStop",
        &world.person(),
        ("", &json!({})),
        &json!({"agent_id":"worker"}),
    );
    assert_eq!(held["decision"], "block", "{held}");
    subagent(&parent, "worker", "SubagentStop", "", &json!({}));
    world.check_goes_on();
    support::wait_until("the refusal to be sent", LIMIT, || {
        fs::read_to_string(&notes).unwrap().contains("\"told\"")
    });
    let told = parent.next_call(&world.person());
    assert_eq!(told.matches(OFF_THE_LINE).count(), 1, "{told}");
    assert!(
        told.contains("worker change") && told.contains("error: broken"),
        "{told}"
    );
    let name = folder.file_name().unwrap().to_str().unwrap();
    assert!(told.contains(name), "{told}");
    parent.hears_no_more_of(&world.person(), OFF_THE_LINE);
}

#[test]
fn the_author_hears_once_wherever_the_lander_was_killed() {
    let world = World::new();
    world.on();
    let mut daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    support::wait_until("the first lander to rest", LIMIT, || !world.mark().exists());
    daemon.stop();

    world.a_bad_piece_of(&agent, &folder);
    let mut lander = world.lands_while_the_check_holds();
    lander.kill().unwrap();
    lander.wait().unwrap();
    fs::remove_file(world.base.join("during")).unwrap();
    let (_, text) = world.lands_alone();
    assert!(text.contains("is taken out"), "{text}");
    assert!(!world.has("bad.txt"));
    let mut daemon = world.coordinator();
    support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    agent.hears(&folder, OFF_THE_LINE);

    daemon.stop();
    let notes = world.place().join("authors");
    let kept = fs::read_to_string(&notes).unwrap();
    let kept: Vec<_> = kept.lines().filter(|one| !one.contains("told")).collect();
    fs::write(&notes, kept.join("\n") + "\n").unwrap();
    let _daemon = world.coordinator();
    support::wait_until("the author to be noted", LIMIT, || {
        fs::read_to_string(&notes).unwrap().contains("told")
    });
    agent.hears_no_more_of(&folder, OFF_THE_LINE);
}

#[test]
fn an_author_the_coordinator_does_not_know_yet_does_not_count_as_told() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    world.a_bad_piece_of(&agent, &folder);
    let (_, text) = world.lands_alone();
    assert!(text.contains("is taken out"), "{text}");
    let _daemon = world.coordinator();
    support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    let start = agent.event("SessionStart", &world.person(), "", &json!({}));
    fs::write(world.mark(), "").unwrap();
    agent.hears_after(start.to_string(), &folder, OFF_THE_LINE);
}

#[test]
fn an_author_whose_session_began_in_another_repository_hears() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent_that_starts(("claude-code", ONE), &world.cloned("hub", "another"));
    let folder = agent.sent_away();
    let told = world.a_bad_piece_of(&agent, &folder);
    agent.hears_after(told, &folder, OFF_THE_LINE);
}

#[test]
fn an_author_from_antigravity_with_two_folders_open_hears_once() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let event = |name: &str, folders: &[&Path], more: Value| {
        let mut hook = world.command(support::langspan_executable(), &world.person());
        hook.args([
            "hook",
            "antigravity",
            "--event",
            name,
            "--budget-ms",
            "4000",
        ]);
        let mut event = json!({"conversationId": ONE, "workspacePaths": folders});
        event
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        String::from_utf8(support::hook_output(&mut hook, &event).stdout).unwrap()
    };
    let person = world.person();
    let write = json!({"name": "write_to_file", "args": {
        "TargetFile": person.join("mine.txt"), "Overwrite": true, "CodeContent": "x\n",
    }});
    let refusal = event(
        "PreToolUse",
        &[&person],
        json!({"toolCall": write, "stepIdx": 1}),
    );
    let folder = refusal.split("ready: ").nth(1).expect(&refusal);
    let folder = Path::new(folder.split(' ').next().unwrap());
    fs::write(folder.join("bad.txt"), "BROKEN\n").unwrap();
    world.commit(folder, "bad.txt", "bad.txt");

    let (mut told, mut calls) = (String::new(), 0);
    let mut asks = || {
        calls += 1;
        let more = json!({"invocationNum": calls, "initialNumSteps": 1});
        event("PreInvocation", &[&person, folder], more)
    };
    support::wait_for(OFF_THE_LINE, LIMIT, || {
        told += &asks();
        let heard = told.contains(OFF_THE_LINE).then_some(());
        heard.ok_or_else(|| told.clone() + &world.lander_said())
    });
    told += &asks();
    assert_eq!(told.matches(OFF_THE_LINE).count(), 1, "{told}");
}

#[test]
fn an_author_hears_from_a_landing_in_a_linked_folder() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    support::wait_until("the first lander to rest", LIMIT, || !world.mark().exists());
    let lander = fs::File::open(world.place().join("land.lock")).unwrap();
    lander.lock().unwrap();
    let told = world.a_bad_piece_of(&agent, &folder);
    let far = world.base.join("far");
    let add = ["worktree", "add", "-q", "--detach", far.to_str().unwrap()];
    git(&world.person(), &add);
    fs::write(far.join("good.txt"), "x\n").unwrap();
    world.commit(&far, "good.txt", "good.txt");
    let mut land = world.command(support::langspan_executable(), &far);
    let land = land.args(["land", "HEAD"]).stdout(Stdio::null());
    let mut land = land.spawn().unwrap();
    let ask = ["log", "--format=%s", "refs/langspan/line"];
    support::wait_until("the good piece to wait", LIMIT, || {
        git(&world.person(), &ask).contains("good.txt")
    });
    drop(lander);
    assert!(land.wait().unwrap().success());
    agent.hears_after(told, &folder, OFF_THE_LINE);
}

#[test]
fn an_author_who_never_comes_is_asked_for_a_week_and_no_longer() {
    let world = World::new();
    world.on();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    world.a_bad_piece_of(&agent, &folder);
    let (_, text) = world.lands_alone();
    assert!(text.contains("is taken out"), "{text}");
    let _daemon = world.coordinator();
    let is_told = || {
        support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
        let notes = fs::read_to_string(world.place().join("authors")).unwrap();
        notes.contains("told")
    };
    assert!(!is_told());
    for (days, is_over) in [(6, false), (8, true)] {
        let used = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        let folder = fs::File::open(&folder).unwrap();
        folder.set_modified(used).unwrap();
        fs::write(world.mark(), "").unwrap();
        assert_eq!(is_told(), is_over, "after {days} days");
    }
    let said = world.lander_said();
    assert_eq!(said.matches("author_not_told").count(), 1, "{said}");
}

#[test]
fn the_author_hears_though_the_folder_is_gone() {
    let world = World::new();
    world.on();
    let yes = world.place().join("agreed");
    let agreed = fs::read(&yes).unwrap();
    fs::remove_file(&yes).unwrap();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    world.a_bad_piece_of(&agent, &folder);
    agent.event("SessionEnd", &world.person(), "", &json!({}));
    let ended = world.notes(&folder).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    fs::remove_dir_all(&folder).unwrap();
    assert!(world.has("bad.txt"), "it waits for the person");
    fs::write(&yes, agreed).unwrap();
    world.on();
    support::wait_until("the piece to be taken out", LIMIT, || {
        world.lander_said().contains("is taken out")
    });
    let said = agent.event("SessionStart", &world.person(), "", &json!({}));
    agent.hears_after(said.to_string(), &world.person(), OFF_THE_LINE);
}

#[test]
fn the_author_hears_that_main_gave_the_piece_up() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    for file in ["a.txt", "b.txt"] {
        agent.write(&folder.join(file), "x\n").unwrap();
        agent.commits(&folder, file);
        world.lands("the piece", file);
        support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    }
    let hub = world.base.join("hub");
    git(&hub, &["update-ref", "refs/heads/main", "main~2"]);
    fs::write(world.mark(), "").unwrap();
    agent.hears(&folder, "is off the line: main gave it up");
    agent.hears_no_more_of(&folder, "main gave it up");
}

#[test]
fn the_author_hears_that_main_takes_no_pushes() {
    let world = World::new();
    support::write_executable(
        world.base.join("hub/hooks/pre-receive"),
        "#!/bin/sh\necho 'GH006: Protected branch update failed' >&2\nexit 1\n",
    );
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    agent.write(&folder.join("a.txt"), "a\n").unwrap();
    let told = agent.commits(&folder, "a.txt");
    agent.hears_after(told, &folder, "takes no pushes from here");
    support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    fs::write(world.mark(), "").unwrap();
    support::wait_until("the next one to rest", LIMIT, || !world.mark().exists());
    agent.hears_no_more_of(&folder, "takes no pushes from here");
}

#[test]
fn a_killed_landing_of_a_named_commit_is_finished_and_its_author_hears() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    support::wait_until("the first lander to rest", LIMIT, || !world.mark().exists());
    let agent = world.agent(ONE);
    let person = world.person();
    agent.event("SessionStart", &person, "", &json!({}));
    let (good, bad) = (
        world.made_by("good.txt", "good\n"),
        world.made_by("bad.txt", "BROKEN\n"),
    );
    let mut landing: Command = world.landing(&[&good, &bad]);
    world.holds_the_check();
    let mut landing = landing.stdout(Stdio::null()).spawn().unwrap();
    support::wait_until("the check to run", LIMIT, || world.base.join("at").exists());
    landing.kill().unwrap();
    landing.wait().unwrap();
    world.check_goes_on();
    world.lands("the good commit", "good.txt");
    agent.hears(&person, OFF_THE_LINE);

    let (landed, text) = said(&mut world.landing(&[&bad]));
    assert!(!landed && text.contains("fails the check"), "{text}");
    support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    agent.hears_no_more_of(&person, OFF_THE_LINE);
}

impl World {
    fn is_upgraded_while(&self, holds: impl Fn(&World)) {
        self.on();
        let mut daemon = self.coordinator();
        let agent = self.agent(ONE);
        let folder = agent.sent_away();
        support::wait_until("the lander to rest", LIMIT, || !self.mark().exists());
        holds(self);
        let mut told = self.a_bad_piece_of(&agent, &folder);
        told += &agent.write(&folder.join("good.txt"), "good\n").unwrap();
        told += &agent.commits(&folder, "good.txt");
        support::wait_until("the landing to be held", LIMIT, || {
            self.base.join("at").exists()
        });
        daemon.stop();

        let state = self.base.join("state");
        let older = Older::answers_at(&state, Some("0.71.0"), DAEMON);
        let mut hook = self.command(support::langspan_executable(), &folder);
        let hook = hook.env_remove("LANGSPAN_AUTOSTART");
        let hook = hook.args(["hook", "claude-code", "--budget-ms", "4000"]);
        let event = json!({
            "session_id": ONE, "cwd": folder, "hook_event_name": "UserPromptSubmit", "prompt": "go on",
        });
        told += &String::from_utf8_lossy(&support::hook_output(hook, &event).stdout);
        let _next = Replacement(older::replaced(&state).1);
        assert_eq!(older.ended_by(), Some(15));
        assert_eq!(self.on_main(), ["base"], "it is still held");

        self.check_goes_on();
        self.lands("the good piece", "good.txt");
        agent.hears_after(told, &folder, OFF_THE_LINE);
        support::wait_until("the lander to rest", LIMIT, || !self.mark().exists());
        agent.hears_no_more_of(&folder, OFF_THE_LINE);
        assert_eq!(self.on_main(), ["good.txt", "base"]);
        assert!(!self.has("bad.txt"));
    }
}

struct Replacement(u32);

impl Drop for Replacement {
    fn drop(&mut self) {
        let pid = i32::try_from(self.0).unwrap();
        let pid = rustix::process::Pid::from_raw(pid).unwrap();
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

#[test]
fn a_hook_that_replaces_the_coordinator_during_the_check_lands_every_piece_once() {
    World::new().is_upgraded_while(World::holds_the_check);
}

#[test]
fn a_hook_that_replaces_the_coordinator_before_main_moves_lands_every_piece_once() {
    World::new().is_upgraded_while(|world| {
        support::write_executable(
            world.base.join("hub/hooks/pre-receive"),
            format!(
                "#!/bin/sh\nHOME='{}'\ntouch \"$HOME/at\"; {}\n",
                world.base.display(),
                support::until_there("$HOME/go")
            ),
        );
    });
}

#[test]
fn two_names_that_are_one_file_here_hold_no_other_piece() {
    let world = World::new();
    fs::write(world.base.join("CASE"), "").unwrap();
    if !world.base.join("case").exists() {
        eprintln!("skipped: this disk tells README.md and Readme.md apart");
        return;
    }
    let folder = world.folder("one");
    world.piece(&folder, "README.md");
    fs::write(world.base.join("other"), "other\n").unwrap();
    let other = world.base.join("other");
    let blob = git(&folder, &["hash-object", "-w", other.to_str().unwrap()]);
    let other = format!("100644,{},Readme.md", blob.trim());
    git(&folder, &["config", "core.ignorecase", "false"]);
    git(&folder, &["update-index", "--add", "--cacheinfo", &other]);
    let text = world.commits(&folder, &["-m", "twice"]);
    assert!(text.contains("is on the line."), "{text}");
    world.piece(&folder, "c.txt");
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed, "{text}");
    assert_eq!(world.on_main(), ["c.txt", "README.md", "base"], "{text}");
    assert!(
        text.contains("README.md") && text.contains("Readme.md"),
        "{text}"
    );
}

#[test]
fn a_file_committed_against_the_projects_own_line_ends_holds_no_piece() {
    let world = World::new();
    world.main_gets_text("old.txt", "one\r\ntwo\r\n");
    world.main_gets_text(".gitattributes", "*.txt text\n");
    let folder = world.folder("one");
    for file in ["a.md", "b.md"] {
        world.piece(&folder, file);
        let (landed, text) = world.line(&world.person(), &["land"]);
        assert!(landed, "{text}");
    }
    assert_eq!(world.on_main()[..2], ["b.md", "a.md"]);
}

#[test]
fn an_author_hears_though_the_next_lander_cannot_fetch() {
    let world = World::new();
    world.on();
    let mut daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    support::wait_until("the first lander to rest", LIMIT, || !world.mark().exists());
    agent.next_call(&folder);
    daemon.stop();
    world.a_bad_piece_of(&agent, &folder);
    let (_, text) = world.lands_alone();
    assert!(text.contains("is taken out"), "{text}");
    let hub = world.base.join("hub");
    fs::rename(hub.join("HEAD"), hub.join("away")).unwrap();
    fs::write(world.mark(), "").unwrap();
    let _daemon = world.coordinator();
    support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    agent.hears(&folder, OFF_THE_LINE);
}

impl World {
    fn made_by(&self, file: &str, text: &str) -> String {
        let person = self.person();
        fs::write(person.join(file), text).unwrap();
        self.commit(&person, file, file);
        let commit = self.is("HEAD");
        git(&person, &["update-ref", "refs/heads/main", "HEAD^"]);
        let who = format!("langspan commit --mine claude-code.{ONE}");
        let as_commit_mine = ["update-ref", "-m", &who, "refs/heads/main", &commit];
        git(&person, &as_commit_mine);
        commit
    }
}

#[test]
fn whoever_lands_a_commit_by_name_hears_from_the_command_alone() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    support::wait_until("the first lander to rest", LIMIT, || !world.mark().exists());
    let (agent, person) = (world.agent(ONE), world.person());
    agent.event("SessionStart", &person, "", &json!({}));
    let bad = world.made_by("bad.txt", "BROKEN\n");
    let bin = world.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let slow = r#"#!/bin/sh
PATH=${PATH#*:}
case " $* " in *" update-ref refs/langspan/line "*) git "$@"; done=$?; sleep 3; exit $done ;; esac
exec git "$@"
"#;
    support::write_executable(bin.join("git"), slow);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let (landed, text) = said(world.landing(&[&bad]).env("PATH", path));
    assert!(!landed && text.contains("fails the check"), "{text}");
    support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    agent.hears_no_more_of(&person, OFF_THE_LINE);
}

#[test]
fn a_commit_that_clashes_when_it_is_sent_again_is_not_told_again() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    support::wait_until("the first lander to rest", LIMIT, || !world.mark().exists());
    let (agent, person) = (world.agent(ONE), world.person());
    agent.event("SessionStart", &person, "", &json!({}));
    let bad = world.made_by("bad.txt", "BROKEN\n");
    world.main_gets_text("other.txt", "x\n");
    let (landed, text) = world.land(&[&bad]);
    assert!(!landed && text.contains("fails the check"), "{text}");
    world.main_gets_text("bad.txt", "of somebody else\n");
    let (landed, text) = world.land(&[&bad]);
    assert!(!landed && text.contains("clashes with main"), "{text}");
    fs::write(world.mark(), "").unwrap();
    support::wait_until("the lander to rest", LIMIT, || !world.mark().exists());
    agent.hears_no_more_of(&person, "off the line");
}

#[test]
fn a_commit_that_lands_the_second_time_is_not_called_lost() {
    let world = World::new();
    let one = world.made("one.txt", "1\n");
    let two = world.made("one.txt", "2\n");
    world.main_gets_text("other.txt", "x\n");
    world.during("if [ -e one.txt ]; then echo 'error: one'; exit 1; fi\n");
    let (landed, text) = world.land(&[&one, &two]);
    assert!(!landed, "{text}");
    world.during("");
    world.main_gets_text("one.txt", "1\n");
    let (landed, text) = world.land(&[&two]);
    assert!(landed && text.contains("is on main"), "{text}");
}

#[test]
fn own_verdict_at_stop_distinguishes_queued_from_delivered() {
    for delivered in [false, true] {
        let world = World::new();
        world.on();
        let _daemon = world.coordinator();
        let agent = world.agent(ONE);
        let folder = agent.sent_away();
        world.holds_the_check();
        world.a_bad_piece_of(&agent, &folder);
        world.check_goes_on();
        let authors = world.place().join("authors");
        support::wait_until("refusal queued", LIMIT, || {
            fs::read_to_string(&authors).unwrap().contains("\"told\"")
        });
        if delivered {
            agent.hears(&folder, OFF_THE_LINE);
        }
        let reply = agent.event("Stop", &world.person(), "", &json!({}));
        if delivered {
            assert!(reply.is_null(), "{reply}");
        } else {
            assert_eq!(reply["decision"], "block", "{reply}");
            assert!(reply["reason"].as_str().unwrap().contains("error: broken"));
        }
        agent.hears_no_more_of(&folder, OFF_THE_LINE);
    }
}

#[test]
fn own_verdict_blocks_stop_once_for_each_attempt() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let folder = agent.sent_away();
    let stop = || agent.event("Stop", &world.person(), "", &json!({}));
    for (content, good) in [("BROKEN\n", false), ("fixed\n", true)] {
        world.holds_the_check();
        agent.write(&folder.join("mine.txt"), content).unwrap();
        agent.commits(&folder, "mine.txt");
        let commit = git(&folder, &["rev-parse", "HEAD"]);
        support::wait_until("check started", LIMIT, || world.base.join("at").exists());
        let active = agent.event_with(
            "Stop",
            &world.person(),
            ("", &json!({})),
            &json!({"stop_hook_active": true}),
        );
        assert!(active.is_null(), "{active}");
        let reply = stop();
        assert_eq!(reply["decision"], "block", "{reply}");
        assert!(
            reply["reason"]
                .as_str()
                .unwrap()
                .contains(&format!("langspan land {:.10}", commit))
        );
        assert!(stop().is_null());
        let mut land = world.landing(&[commit.trim()]);
        let child = land
            .current_dir(&folder)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        world.check_goes_on();
        let output = child.wait_with_output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.success(), good, "{text}");
        if good {
            assert!(text.contains("is on main as"), "{text}");
        } else {
            assert!(
                text.contains("error: broken") && text.contains("Full log:"),
                "{text}"
            );
            assert!(world.line(&folder, &["back", commit.trim()]).0);
        }
        assert!(stop().is_null());
        for file in ["at", "go"] {
            fs::remove_file(world.base.join(file)).unwrap();
        }
    }
}
