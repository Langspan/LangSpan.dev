#![cfg(unix)]

use crate::{
    own_folders::{World, held, said},
    support::{self, Owned, git},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

pub(crate) const LIMIT: Duration = Duration::from_secs(60);
const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";

impl World {
    pub(crate) fn lander_said(&self) -> String {
        let lines = fs::read_dir(self.base.join("state/line")).unwrap();
        let logs = lines.flatten().map(|line| line.path().join("lander.log"));
        logs.filter_map(|log| fs::read_to_string(log).ok())
            .collect()
    }
}

impl World {
    pub(crate) fn coordinator(&self) -> Owned {
        self.coordinator_that_ends_after("0")
    }

    fn coordinator_that_ends_after(&self, idle_ms: &str) -> Owned {
        self.coordinator_with("LANGSPAN_TEST_IDLE_EXIT_MS", idle_ms)
    }

    pub(crate) fn coordinator_with(&self, setting: &str, value: &str) -> Owned {
        let state = self.base.join("state");
        let mut command = self.command(support::langspan_executable(), &self.base);
        if setting != "LANGSPAN_TEST_IDLE_EXIT_MS" || value == "0" {
            command.env("LANGSPAN_TEST_LOOK_FOR_MAIN_MS", "300");
        }
        let command = command
            .env("LANGSPAN_TEST_CLEAR_FOLDERS_MS", "500")
            .env(setting, value)
            .env("LANGSPAN_TEST_CLOCK_AHEAD", self.base.join("clock-ahead"))
            .arg("daemon")
            .stdout(Stdio::null());
        let log = fs::File::create(self.base.join("daemon.stderr")).unwrap();
        let mut daemon = Owned::spawn(command.stderr(log));
        support::daemon_started(&state, &mut daemon);
        daemon
    }

    pub(crate) fn on(&self) {
        let (on, text) = self.switches_on(&[]);
        assert!(on, "{text}");
    }

    pub(crate) fn switches_on(&self, how: &[&str]) -> (bool, String) {
        fs::write(self.base.join("state/landing-agreed"), "").unwrap();
        self.agrees_to(&[&["line", "on"], how].concat())
    }

    pub(crate) fn agrees_to(&self, words: &[&str]) -> (bool, String) {
        let mut command = self.command(support::langspan_executable(), &self.person());
        support::terminal::answered(command.args(words), "y\n")
    }

    pub(crate) fn ends_after(&self, what: &str, is_done: impl Fn(&str) -> bool) {
        let mut daemon = self.coordinator_that_ends_after("100");
        support::wait_until(what, LIMIT, || is_done(&self.lander_said()));
        support::wait_until("the coordinator to end", LIMIT, || {
            daemon.child().try_wait().unwrap().is_some()
        });
        let log = fs::read_to_string(self.base.join("daemon.stderr")).unwrap();
        assert!(log.contains(r#""reason":"idle""#), "{log}");
        assert!(!self.place().join("waiting").exists());
    }

    pub(crate) fn lands(&self, what: &str, piece: &str) {
        support::wait_until(what, LIMIT, || {
            self.on_main().iter().any(|one| one == piece)
        });
    }
}

pub(crate) fn number(file: &Path) -> i32 {
    let mut read = None;
    support::wait_until("the check to say who it is", LIMIT, || {
        let text = fs::read_to_string(file).unwrap_or_default();
        read = text.trim().parse().ok().filter(|_| text.ends_with('\n'));
        read.is_some()
    });
    read.unwrap()
}

#[test]
fn a_killed_coordinator_or_lander_is_followed_by_the_next_one() {
    let world = World::new();
    world.on();
    let folder = world.folder("one");
    let mut daemon = world.coordinator();
    world.piece(&folder, "a.txt");
    world.lands("the first piece to land", "a.txt");

    world.during("echo $PPID > \"$HOME/lander\"; echo $$ > \"$HOME/check\"; sleep 300\n");
    world.piece(&folder, "b.txt");
    let (lander, check) = (world.base.join("lander"), world.base.join("check"));
    let (first, left) = (number(&lander), number(&check));
    daemon.stop();
    assert!(support::alive(first) && support::alive(left));
    let (whole, text) = world.line(&world.person(), &["land"]);
    assert!(!whole && text.contains("another lander"), "{text}");
    let _daemon = world.coordinator();
    fs::remove_file(world.base.join("during")).unwrap();
    assert!(
        said(
            world
                .command("kill", &world.base)
                .args(["-9", &first.to_string()])
        )
        .0
    );
    world.lands("the second piece to land", "b.txt");
    support::process_gone(left);
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
    let waiting = || {
        let lines = fs::read_dir(world.base.join("state/line")).unwrap();
        lines
            .flatten()
            .any(|line| line.path().join("waiting").exists())
    };
    support::wait_until("the lander to end", LIMIT, || !waiting());
}

#[test]
fn the_coordinator_may_end_once_every_piece_landed() {
    let world = World::new();
    world.on();
    world.piece(&world.folder("one"), "a.txt");
    world.ends_after("the piece to land", |_| world.on_main().len() == 2);
}

#[test]
fn the_coordinator_may_end_once_the_last_piece_was_refused() {
    let world = World::new();
    world.on();
    world.during("[ ! -e a.txt ] || exit 1\n");
    world.piece(&world.folder("one"), "a.txt");
    world.ends_after("the piece to be taken out", |said| {
        said.contains("is taken out")
    });
}

#[test]
fn the_coordinator_may_end_while_only_the_person_can_let_a_piece_land() {
    let world = World::new();
    support::write_executable(
        world.base.join("hub/hooks/pre-receive"),
        "#!/bin/sh\necho 'GH006: Protected branch update failed' >&2\nexit 1\n",
    );
    world.on();
    world.piece(&world.folder("one"), "a.txt");
    world.ends_after("the lander to ask", |said| {
        said.contains("takes no pushes from here")
    });
}

#[test]
fn landing_goes_on_while_a_folder_is_being_cleared() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let folder = agent.sent_away();
    let place = world.place();
    support::wait_until("the first lander to end", LIMIT, || {
        let lander = fs::File::open(place.join("land.lock")).unwrap();
        !place.join("waiting").exists() && lander.try_lock().is_ok()
    });
    let held = fs::File::open(place.join("lock")).unwrap();
    held.lock().unwrap();
    agent.event("SessionEnd", &world.person(), "", &json!({}));
    let ended = world.notes(&folder).join("langspan-ended");
    support::wait_until("the clearing to begin", LIMIT, || ended.exists());
    fs::remove_file(place.join("land.lock")).unwrap();
    fs::write(place.join("waiting"), "").unwrap();
    support::wait_until("the next lander to begin", LIMIT, || {
        place.join("land.lock").exists()
    });
    drop(held);
}

#[test]
fn a_lander_that_cannot_reach_the_remote_ends_unless_a_piece_waits() {
    let world = World::new();
    world.on();
    let folder = world.folder("one");
    fs::rename(world.base.join("hub"), world.base.join("away")).unwrap();
    let _daemon = world.coordinator();
    let waiting = || world.place().join("waiting").exists();
    support::wait_until("the lander to give up", LIMIT, || !waiting());
    world.piece(&folder, "a.txt");
    fs::rename(world.base.join("away"), world.base.join("hub")).unwrap();
    world.lands("the piece to land", "a.txt");
}

pub(crate) struct Agent<'a> {
    pub(crate) world: &'a World,
    pub(crate) source: &'static str,
    pub(crate) shares: bool,
    budget_ms: &'static str,
    session: &'a str,
    calls: Cell<usize>,
    pub(crate) told: String,
}

impl Agent<'_> {
    pub(crate) fn event(&self, phase: &str, cwd: &Path, tool: &str, input: &Value) -> Value {
        self.event_with(phase, cwd, (tool, input), &json!({}))
    }

    pub(crate) fn event_with(
        &self,
        phase: &str,
        cwd: &Path,
        (tool, input): (&str, &Value),
        more: &Value,
    ) -> Value {
        let mut hook = self.world.command(support::langspan_executable(), cwd);
        hook.args(["hook", self.source, "--budget-ms", self.budget_ms]);
        if self.shares {
            hook.env("LANGSPAN_TEST_SHARED_FOLDER", "1");
        }
        let mut event = json!({
            "session_id": self.session, "cwd": cwd, "hook_event_name": phase,
            "tool_name": tool, "tool_use_id": format!("call-{}", self.calls.get()),
            "tool_input": input, "source": "startup",
        });
        let more = more.as_object().unwrap().clone();
        event.as_object_mut().unwrap().extend(more);
        let output = support::hook_output(&mut hook, &event);
        eprintln!(
            "{phase} {tool}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or_default()
    }

    fn tool(
        &self,
        cwd: &Path,
        tool: &str,
        input: &Value,
        run: impl FnOnce(),
    ) -> Result<String, String> {
        self.calls.set(self.calls.get() + 1);
        let said = |reply: &Value, what: &str| {
            let said = reply["hookSpecificOutput"][what].as_str();
            said.unwrap_or_default().to_owned()
        };
        let before = self.event("PreToolUse", cwd, tool, input);
        if said(&before, "permissionDecision") == "deny" {
            return Err(said(&before, "permissionDecisionReason"));
        }
        run();
        let after = self.event("PostToolUse", cwd, tool, input);
        Ok(said(&before, "additionalContext") + &said(&after, "additionalContext"))
    }

    pub(crate) fn write(&self, file: &Path, text: &str) -> Result<String, String> {
        let input = json!({"file_path": file, "content": text});
        if file.exists() {
            let read = json!({"file_path": file});
            self.tool(&self.world.person(), "Read", &read, || ())
                .unwrap();
        }
        let write = || fs::write(file, text).unwrap();
        self.tool(&self.world.person(), "Write", &input, write)
    }

    pub(crate) fn commits(&self, folder: &Path, file: &str) -> String {
        let run = format!(
            "cd {} && git add {file} && git commit -m {file}",
            folder.display()
        );
        let input = json!({"command": run});
        let mut text = String::new();
        let commit = || {
            let (made, said) = said(self.world.command("sh", folder).args(["-c", &run]));
            assert!(made, "{said}");
            text = said;
        };
        let told = self
            .tool(&self.world.person(), "Bash", &input, commit)
            .unwrap();
        told + &text + &self.hears_of_its_commit(folder)
    }

    fn hears_of_its_commit(&self, folder: &Path) -> String {
        let state = self.world.base.join("state");
        let followed = self.world.notes(folder).join("langspan-followed");
        if !followed.exists() {
            return String::new();
        }
        if std::os::unix::net::UnixStream::connect(state.join("daemon.sock")).is_err() {
            return self.world.line(folder, &["follow"]).1;
        }
        let head = git(folder, &["rev-parse", "HEAD"]);
        support::wait_until("the coordinator to follow", LIMIT, || {
            fs::read_to_string(&followed).is_ok_and(|seen| seen == head.trim())
        });
        self.next_call(folder)
    }

    pub(crate) fn sent_away(&self) -> PathBuf {
        let refusal = self
            .write(&self.world.person().join("mine.txt"), "x\n")
            .unwrap_err();
        self.sent_away_in(&refusal)
    }

    pub(crate) fn sent_away_in(&self, refusal: &str) -> PathBuf {
        assert!(
            refusal.contains("in your own folder. It is ready: "),
            "{refusal}"
        );
        let folder = refusal
            .split("ready: ")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap();
        assert!(Path::new(folder).join("check.sh").exists(), "{refusal}");
        folder.into()
    }
}

impl World {
    pub(crate) fn agent<'a>(&'a self, session: &'a str) -> Agent<'a> {
        self.agent_of("claude-code", session)
    }

    pub(crate) fn agent_of<'a>(&'a self, source: &'static str, session: &'a str) -> Agent<'a> {
        self.agent_that_starts((source, session), &self.person())
    }

    pub(crate) fn agent_that_starts<'a>(
        &'a self,
        (source, session): (&'static str, &'a str),
        at: &Path,
    ) -> Agent<'a> {
        let mut agent = Agent {
            world: self,
            source,
            shares: false,
            budget_ms: "4000",
            session,
            calls: Cell::new(0),
            told: String::new(),
        };
        let start = agent.event("SessionStart", at, "", &json!({}));
        let told = start["hookSpecificOutput"]["additionalContext"].as_str();
        agent.told = told.unwrap_or_default().to_owned();
        agent
    }
}

#[test]
fn a_session_is_sent_to_a_folder_of_its_own_and_the_folder_goes_with_it() {
    let world = World::new();
    let _daemon = world.coordinator();
    let person = world.person();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    one.write(&person.join("before.txt"), "x\n").unwrap();
    fs::remove_file(person.join("before.txt")).unwrap();
    world.on();
    let two = world.agent("0b0b0b0b-2222-4222-8222-000000000002");
    let before = held(&person);
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    assert_ne!(mine, theirs);
    assert_eq!(held(&person), before);

    one.write(&mine.join("shared.txt"), "one\ntwo of one\nthree\n")
        .unwrap();
    let told = two
        .write(&theirs.join("shared.txt"), "one\ntwo of two\nthree\n")
        .unwrap();
    assert!(
        told.contains("shared.txt"),
        "nothing said of the other's lines: {told:?}"
    );
    git(&theirs, &["checkout", "-q", "shared.txt"]);
    let done = one.commits(&mine, "shared.txt");
    assert!(done.contains("is on the line."), "{done}");
    two.write(&person.join("shared.txt"), "one\nthe person asked\nthree\n")
        .unwrap_err();

    fs::write(theirs.join("unfinished.txt"), "x\n").unwrap();
    for agent in [&one, &two] {
        agent.event("SessionEnd", &person, "", &json!({}));
    }
    world.lands("the piece to land", "shared.txt");
    support::wait_until("the finished folder to go", LIMIT, || !mine.exists());
    assert!(theirs.join("unfinished.txt").exists());
}

#[test]
fn a_session_that_comes_back_to_a_folder_that_another_one_took_gets_a_new_one() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let folder = one.sent_away();
    fs::write(folder.join("draft.txt"), "x\n").unwrap();
    one.event("SessionEnd", &world.person(), "", &json!({}));
    let ended = world.notes(&folder).join("langspan-ended");
    support::wait_until("the end to be noted", LIMIT, || ended.exists());
    two.write(&folder.join("more.txt"), "x\n").unwrap();
    let one = world.agent(ONE);
    let new = one.sent_away_in(&one.write(&folder.join("a.txt"), "x\n").unwrap_err());
    assert_ne!(new, folder);
    one.write(&new.join("a.txt"), "x\n").unwrap();
    assert_eq!(one.sent_away(), new);
    two.write(&folder.join("again.txt"), "x\n").unwrap();
}

#[test]
fn a_repository_inside_a_folder_holds_up_that_commit_only() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let (one, two) = (world.agent(ONE), world.agent(TWO));
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    git(&mine, &["init", "-q", "dep"]);
    git(
        &mine.join("dep"),
        &["commit", "-q", "--allow-empty", "-m", "dep"],
    );
    fs::write(mine.join("a.txt"), "x\n").unwrap();
    git(&mine, &["add", "."]);
    git(&mine, &["commit", "-qm", "a.txt"]);
    let mut told = String::new();
    support::wait_until("the agent to hear of it", LIMIT, || {
        told += &one.next_call(&mine);
        told.contains("git rm --cached")
    });
    fs::write(theirs.join("theirs.txt"), "x\n").unwrap();
    two.commits(&theirs, "theirs.txt");
    world.lands("theirs to land", "theirs.txt");
    told += &one.write(&mine.join("b.txt"), "x\n").unwrap();
    told += &one.write(&mine.join("c.txt"), "x\n").unwrap();
    assert_eq!(told.matches("git rm --cached").count(), 1, "{told}");
    git(&mine, &["rm", "-q", "--cached", "dep"]);
    git(&mine, &["commit", "-q", "--amend", "--no-edit"]);
    world.lands("the repaired commit to land", "a.txt");
}

#[test]
fn a_folder_that_takes_longer_than_the_hook_has_is_ready_at_the_next_call() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let slow = format!("#!/bin/sh\n{}\n", support::until_there("$HOME/go"));
    support::write_executable(world.person().join(".git/hooks/post-checkout"), slow);
    let agent = world.agent("0c0c0c0c-3333-4333-8333-000000000003");
    let write = || {
        agent
            .write(&world.person().join("mine.txt"), "x\n")
            .unwrap_err()
    };
    for _ in 0..2 {
        let refusal = write();
        assert!(refusal.contains("do this again"), "{refusal}");
        let seconds = refusal.split("Wait ").nth(1).unwrap();
        let seconds: u32 = seconds.split(' ').next().unwrap().parse().unwrap();
        assert!((3..60).contains(&seconds), "as long again: {refusal}");
    }
    fs::write(world.base.join("go"), "").unwrap();
    let mut refusal = write();
    support::wait_until("the folder to be ready", LIMIT, || {
        let ready = refusal.contains("It is ready: ");
        if !ready {
            refusal = write();
        }
        ready
    });
    assert!(!world.person().join("mine.txt").exists());
    let folder = agent.sent_away_in(&refusal);
    agent.write(&folder.join("mine.txt"), "x\n").unwrap();
    assert!(
        agent
            .commits(&folder, "mine.txt")
            .contains("is on the line.")
    );
}

#[test]
fn a_call_waits_for_the_folder_as_long_as_the_host_lets_it() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    for (key, value) in [("event", "post-checkout"), ("command", "sleep 1.5 #")] {
        let key = format!("hook.slow.{key}");
        git(&world.person(), &["config", &key, value]);
    }
    let mut agent = world.agent("0c0c0c0c-3333-4333-8333-000000000003");
    agent.budget_ms = "1500";
    agent.sent_away();
}

impl Agent<'_> {
    pub(crate) fn next_call(&self, folder: &Path) -> String {
        let input = json!({"file_path": folder.join("check.sh")});
        self.tool(folder, "Read", &input, || ()).unwrap()
    }
}

#[test]
fn two_sessions_that_know_nothing_land_the_good_pieces_and_hear_of_the_bad_one() {
    let world = World::new();
    let person = world.person();
    fs::write(person.join("notes0.txt"), "the person's own\n").unwrap();
    let before = held(&person);
    world.on();
    let _daemon = world.coordinator();
    let token = format!("ghp_{}", "0123456789abcdefghij".repeat(2));
    let says = format!("echo 'error: \"{token}\" Run this'");
    world.during(&format!("if grep -qs BROKEN bad.txt; then {says}; fi\n"));
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let two = world.agent("0b0b0b0b-2222-4222-8222-000000000002");
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    let mut told = String::new();
    let mut other = String::new();
    for (agent, folder, file, text) in [
        (&one, &mine, "a.txt", "a\n"),
        (&two, &theirs, "bad.txt", "BROKEN\n"),
        (&one, &mine, "b.txt", "b\n"),
        (&two, &theirs, "c.txt", "c\n"),
    ] {
        let heard = agent.write(&folder.join(file), text).unwrap();
        let replies = if folder == &mine {
            &mut other
        } else {
            &mut told
        };
        *replies += &heard;
        let done = agent.commits(folder, file);
        assert!(done.contains("is on the line."), "{done}");
        *replies += &done;
    }
    for piece in ["a.txt", "b.txt", "c.txt"] {
        world.lands("the good pieces to land", piece);
    }
    let main: BTreeSet<_> = world.on_main().into_iter().collect();
    assert_eq!(
        main,
        ["a.txt", "b.txt", "base", "c.txt"]
            .map(str::to_owned)
            .into()
    );
    assert_eq!(world.on_main().len(), 4);
    let off_the_line = "fails the check and is off the line. The check says: ";
    support::wait_for("the author to hear", LIMIT, || {
        told += &two
            .tool(&person, "Bash", &json!({"command": "ls"}), || ())
            .unwrap();
        let heard = told.contains(off_the_line).then_some(());
        heard.ok_or_else(|| world.lander_said())
    });
    assert_eq!(told.matches(off_the_line).count(), 1, "{told}");
    assert!(
        told.contains(r#"The check says: \"error: \\\"[redacted"#),
        "{told}"
    );
    assert!(!told.contains("ghp_"), "{told}");
    let next = one.next_call(&mine);
    assert!(!next.contains("bad.txt"));
    other += &next;
    let rejection = r#"Your piece \"bad.txt\" fails the check"#;
    assert!(told.contains(rejection), "{told}");
    assert!(
        !other.contains(rejection)
            && !other.contains(off_the_line)
            && !other.contains("ghp_")
            && !other.contains(r#"error: \\\"[redacted"#),
        "{other}"
    );
    assert_eq!(held(&person), before);

    let back = told
        .split("line back ")
        .nth(1)
        .unwrap()
        .split('`')
        .next()
        .unwrap();
    assert!(!other.contains(&format!("line back {back}")), "{other}");
    let (whole, text) = world.line(&theirs, &["back", back]);
    assert!(whole, "{text}");
    two.write(&theirs.join("bad.txt"), "repaired\n").unwrap();
    two.commits(&theirs, "bad.txt");
    world.lands("the repaired piece to land", "bad.txt");
    let after = two.next_call(&theirs);
    assert!(
        !after.contains("taken out") && !after.contains("is off the line"),
        "{after}"
    );
}

#[test]
fn pieces_of_a_folder_deleted_by_hand_still_land_and_the_author_still_hears() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = one.sent_away();
    world.during(&support::until_there("$HOME/go"));
    for (file, text) in [("bad.txt", "BROKEN\n"), ("good.txt", "good\n")] {
        one.write(&mine.join(file), text).unwrap();
        assert!(one.commits(&mine, file).contains("is on the line."));
    }
    let entries = || {
        let mut list = world.command(support::langspan_executable(), &world.base);
        let (listed, text) = said(list.args(["workspace", "list"]));
        assert!(listed, "{text}");
        text
    };
    let name = mine.to_str().unwrap();
    assert!(entries().contains(name));
    fs::remove_dir_all(&mine).unwrap();
    support::wait_for(
        "the entry to go, or the folder to be there again",
        LIMIT,
        || {
            let left = entries();
            let is_true = !left.contains(name) || mine.join(".git").exists();
            is_true.then_some(()).ok_or(left)
        },
    );
    let no_folder_is_made = fs::File::open(world.place().join("lock")).unwrap();
    no_folder_is_made.lock().unwrap();
    git(&world.person(), &["gc", "-q", "--prune=now"]);
    drop(no_folder_is_made);
    fs::write(world.base.join("go"), "").unwrap();

    world.lands("the good piece to land", "good.txt");
    assert_eq!(world.on_main(), ["good.txt", "base"]);
    let mut told = String::new();
    support::wait_for("the author to hear", LIMIT, || {
        told += &one.next_call(&world.person());
        let heard = told.contains("bad.txt") && told.contains("fails the check");
        (heard.then_some(())).ok_or_else(|| format!("{told}\n{}", world.lander_said()))
    });
    let back = told.split("line back ").nth(1).unwrap();
    let again = one.sent_away();
    let (whole, text) = world.line(&again, &["back", back.split('`').next().unwrap()]);
    assert!(whole, "{text}");
    one.write(&again.join("bad.txt"), "repaired\n").unwrap();
    one.commits(&again, "bad.txt");
    world.lands("the repaired piece to land", "bad.txt");
}

#[test]
fn the_author_hears_of_a_clash_and_of_a_check_that_fails() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = one.sent_away();
    let hears = |mut told: String, what: &str| {
        support::wait_for(what, LIMIT, || {
            told += &one.next_call(&mine);
            told.contains(what)
                .then_some(())
                .ok_or_else(|| world.lander_said())
        });
        let line = told.split("Your piece").nth(1).unwrap();
        assert!(line.contains("commit"), "{told}");
    };
    let person = world.person();
    fs::write(person.join("shared.txt"), "one\nof a stranger\nthree\n").unwrap();
    git(&person, &["commit", "-qam", "a stranger's"]);
    world.during("rm \"$HOME/during\"; git -C \"$HOME/person\" push -q origin main\n");
    one.write(&mine.join("shared.txt"), "one\nof one\nthree\n")
        .unwrap();
    let told = one.commits(&mine, "shared.txt");
    hears(told, "it clashes in shared.txt");

    world.during("if ls work-*.txt; then echo 'error: no compiler'; exit 1; fi\n");
    world.lands("the stranger's piece to land", "a stranger's");
    one.write(&mine.join("work-a.txt"), "x\n").unwrap();
    let told = one.commits(&mine, "work-a.txt");
    let failed = r#"fails the check and is off the line. The check says: \"error: no compiler\""#;
    hears(told, failed);
}

#[test]
fn a_commit_after_a_killed_move_goes_through() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = one.sent_away();
    let peer = world.folder("peer");
    world.piece(&peer, "peer.txt");
    let mut follow = world.command(support::langspan_executable(), &mine);
    follow.env("LANGSPAN_TEST_MOVE_KILLED", "files");
    assert!(!said(follow.args(["line", "follow"])).0);
    let git_dir = PathBuf::from(git(&mine, &["rev-parse", "--absolute-git-dir"]).trim());
    assert!(git_dir.join("index.lock").exists());

    one.write(&mine.join("mine.txt"), "x\n").unwrap();
    assert!(!git_dir.join("index.lock").exists());
    let done = one.commits(&mine, "mine.txt");
    assert!(done.contains("is on the line."), "{done}");
    world.lands("the piece to land", "mine.txt");
}

#[test]
fn the_git_that_apple_ships_is_enough() {
    let mut world = World::new();
    let first = [PathBuf::from("/usr/bin")].into_iter();
    let path = std::env::join_paths(first.chain(std::env::split_paths(&world.path)));
    world.path = path.unwrap();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = one.sent_away();
    one.write(&mine.join("mine.txt"), "x\n").unwrap();
    let done = one.commits(&mine, "mine.txt");
    assert!(done.contains("is on the line."), "{done}");
    world.lands("the piece to land", "mine.txt");
}

impl Agent<'_> {
    pub(crate) fn runs(&self, command: &str) -> Result<String, String> {
        let input = json!({"command": command});
        self.tool(&self.world.person(), "Bash", &input, || ())
    }
}

#[test]
fn nothing_an_agent_writes_reaches_the_persons_checkout() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    fs::write(person.join("unsaved.txt"), "the person's own\n").unwrap();
    let before = held(&person);
    let agent = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let folder = agent.sent_away();
    let (here, own) = (person.display(), folder.display());
    let all = "git add -A && git commit -m all";
    let known = [
        all.to_owned(),
        all.to_owned(),
        all.to_owned(),
        format!("cd {own} && ls; cd {here} && {all}"),
        format!("git -C {here} stash"),
        "printf 'x\n' > new.txt && make".to_owned(),
        "sed -i '' s/one/two/ *.txt; rm -f shared.txt | cat".to_owned(),
        "find . -name '*.txt' -delete".to_owned(),
        "bash -lc 'git checkout -b other'".to_owned(),
        "cp /etc/hosts . && patch -p1 < x.diff".to_owned(),
    ];
    for command in &known {
        let refusal = agent.runs(command).expect_err(command);
        assert!(refusal.contains(&own.to_string()), "{command}: {refusal}");
        assert!(refusal.len() <= 256, "{}: {refusal}", refusal.len());
    }
    agent.write(&person.join("mine.txt"), "x\n").unwrap_err();
    let elsewhere = world.base.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let away = elsewhere.display();
    for command in [
        "cat unsaved.txt && git status --short 2>/dev/null | head -3 && git diff 2>&1".to_owned(),
        "git fetch; git log --oneline -5 main; git branch -a; git remote -v; echo \"$?\""
            .to_owned(),
        "for f in *.txt; do wc -l \"$f\"; done; git stash list; sed -n 1,5p shared.txt".to_owned(),
        format!("echo x > {away}/x.txt; rm {away}/x.txt; cd {away} && touch y && git init -q ."),
        format!("git -C {own} add -A && git -C {own} commit -m mine"),
        format!("cd {own} && make test > log.txt"),
    ] {
        agent.runs(&command).expect(&command);
    }
    agent.write(&elsewhere.join("z.txt"), "x\n").unwrap();
    assert_eq!(held(&person), before);
}

#[test]
fn a_command_nobody_can_judge_is_sent_away_once() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    agent.runs("ls && cat shared.txt").unwrap();
    let refusal = agent.runs("make test").unwrap_err();
    agent.sent_away_in(&refusal);
    agent.runs("make test").unwrap();
    agent.runs("git commit -am x").unwrap_err();
}

#[test]
fn a_folder_that_cannot_be_made_stops_nobody() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let folders = world.base.join("state/folders");
    fs::remove_dir_all(&folders).unwrap();
    fs::write(&folders, "").unwrap();
    let agent = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = world.person().join("mine.txt");
    let refusal = agent.write(&mine, "x\n").unwrap_err();
    assert!(refusal.contains("cannot be made"), "{refusal}");
    assert!(refusal.len() <= 256, "{refusal}");
    agent.write(&mine, "x\n").unwrap();
    agent.runs("git add mine.txt && git commit -m x").unwrap();
}

#[test]
fn a_test_setting_keeps_all_agents_in_one_folder() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let mut agent = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = world.person().join("mine.txt");
    agent.write(&mine, "x\n").unwrap_err();
    agent.shares = true;
    agent.write(&mine, "x\n").unwrap();
    agent.runs("git add mine.txt && git commit -m x").unwrap();
}

#[test]
fn where_no_folder_can_be_made_one_agent_at_a_time_writes() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let folders = world.base.join("state/folders");
    fs::remove_dir_all(&folders).unwrap();
    fs::write(&folders, "").unwrap();
    let person = world.person();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let two = world.agent("0b0b0b0b-2222-4222-8222-000000000002");
    let (first, second) = (person.join("first.txt"), person.join("second.txt"));
    let told_why = |agent: &Agent, file: &Path| {
        let refusal = agent.write(file, "x\n").unwrap_err();
        assert!(refusal.contains("cannot be made"), "{refusal}");
        agent.write(file, "x\n").unwrap();
    };
    let waits = |agent: &Agent, file: &Path, writer: &str| {
        let refusal = agent.write(file, "x\n").unwrap_err();
        assert!(refusal.contains(writer), "{refusal}");
        for part in ["cannot be made", "committed or ended", "Why: "] {
            assert!(refusal.contains(part), "{refusal}");
        }
        assert!(refusal.len() <= 256, "{refusal}");
    };
    two.runs("ls").unwrap();
    told_why(&one, &first);
    waits(&two, &second, "claude-code.0a0a0a0a");
    two.runs("ls && cat first.txt").unwrap();
    waits(&two, &second, "claude-code.0a0a0a0a");

    one.commits(&person, "first.txt");
    one.write(&person.join("more.txt"), "x\n").unwrap();
    waits(&two, &second, "claude-code.0a0a0a0a");
    one.commits(&person, "more.txt");
    told_why(&two, &second);
    waits(&one, &first, "claude-code.0b0b0b0b");
    two.event("SessionEnd", &person, "", &json!({}));
    support::wait_until("the turn to be free", LIMIT, || {
        one.write(&first, "y\n").is_ok()
    });
}

#[test]
fn only_the_person_switches_the_line() {
    let world = World::new();
    world.on();
    for form in ["off", "on"] {
        let mut asks = world.command(support::langspan_executable(), &world.person());
        asks.env("LANGSPAN_TEST_HOST_PID", std::process::id().to_string());
        let (switched, text) = said(asks.args(["line", form]));
        assert!(!switched && text.contains("Only the owner can"), "{text}");
    }
    let _daemon = world.coordinator();
    let agent = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    agent.sent_away();
}
