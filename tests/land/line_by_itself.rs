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
        let state = self.base.join("state");
        let mut command = self.command(support::langspan_executable(), &self.base);
        let command = command
            .env("LANGSPAN_TEST_CLEAR_FOLDERS_MS", "500")
            .env("LANGSPAN_TEST_IDLE_EXIT_MS", idle_ms)
            .env("LANGSPAN_TEST_CLOCK_AHEAD", self.base.join("clock-ahead"))
            .arg("daemon")
            .stdout(Stdio::null());
        let log = fs::File::create(self.base.join("daemon.stderr")).unwrap();
        let mut daemon = Owned::spawn(command.stderr(log));
        support::daemon_started(&state, &mut daemon);
        daemon
    }

    pub(crate) fn on(&self) {
        let (on, text) = self.line(&self.person(), &["on"]);
        assert!(on, "{text}");
    }

    fn ends_after(&self, what: &str, is_done: impl Fn(&str) -> bool) {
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
    let git_dir = git(&folder, &["rev-parse", "--absolute-git-dir"]);
    let ended = Path::new(git_dir.trim()).join("langspan-ended");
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
    session: &'a str,
    calls: Cell<usize>,
}

impl Agent<'_> {
    pub(crate) fn event(&self, phase: &str, cwd: &Path, tool: &str, input: &Value) -> Value {
        let mut hook = self.world.command(support::langspan_executable(), cwd);
        hook.args(["hook", "claude-code", "--budget-ms", "4000"]);
        let event = json!({
            "session_id": self.session, "cwd": cwd, "hook_event_name": phase,
            "tool_name": tool, "tool_use_id": format!("call-{}", self.calls.get()),
            "tool_input": input, "source": "startup",
        });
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
        told + &text
    }

    pub(crate) fn sent_away(&self) -> PathBuf {
        let refusal = self
            .write(&self.world.person().join("mine.txt"), "x\n")
            .unwrap_err();
        self.sent_away_in(&refusal)
    }

    fn sent_away_in(&self, refusal: &str) -> PathBuf {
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
        let agent = Agent {
            world: self,
            session,
            calls: Cell::new(0),
        };
        agent.event("SessionStart", &self.person(), "", &json!({}));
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

fn allowed(settings: &Path) -> Vec<String> {
    let now: Value = serde_json::from_slice(&fs::read(settings).unwrap()).unwrap();
    let all = now["permissions"]["additionalDirectories"].as_array();
    let all = all
        .into_iter()
        .flatten()
        .map(|one| one.as_str().unwrap().to_owned());
    all.collect()
}

#[test]
fn claude_code_may_write_in_the_folders_until_the_line_is_off_or_langspan_goes() {
    let world = World::new();
    let settings = world.base.join(".claude/settings.json");
    let langspan = |form: &str| {
        let mut langspan = world.command(support::langspan_executable(), &world.base);
        let ask = [form, "--hosts", "claude-code", "--apply", "--home"];
        let langspan = langspan.args(ask).arg(&world.base).arg("--state-dir");
        let (whole, text) = said(langspan.arg(world.base.join("state")));
        assert!(whole, "{text}");
    };
    fs::create_dir(world.base.join(".claude")).unwrap();
    let own = json!({"permissions": {"additionalDirectories": ["/own/entry"]}});
    let own = serde_json::to_string_pretty(&own).unwrap() + "\n";
    fs::write(&settings, &own).unwrap();
    langspan("install");
    let installed = fs::read_to_string(&settings).unwrap();

    let (on, text) = world.line(&world.person(), &["on"]);
    let now = allowed(&settings);
    let [entry, folders] = &*now else {
        panic!("{now:?}")
    };
    let of_this_one = format!("{}/person-", world.base.join("state/folders").display());
    assert!(
        entry == "/own/entry" && folders.starts_with(&of_this_one),
        "{now:?}"
    );
    assert!(
        on && text.contains(folders.as_str()) && text.contains("line off` takes it out"),
        "{text}"
    );
    world.on();
    assert_eq!(allowed(&settings), now);
    assert!(world.line(&world.person(), &["off"]).0);
    assert_eq!(fs::read_to_string(&settings).unwrap(), installed);

    world.on();
    assert_eq!(allowed(&settings), now);
    let hook = world.person().join(".git/hooks/post-commit");
    assert!(hook.exists());
    langspan("uninstall");
    assert_eq!(fs::read_to_string(&settings).unwrap(), own);
    assert!(!hook.exists());
    assert!(!world.is_on(), "the line outlives LangSpan");

    let theirs = json!({"permissions": {"additionalDirectories": [folders]}});
    fs::write(&settings, theirs.to_string()).unwrap();
    langspan("install");
    world.on();
    assert!(world.line(&world.person(), &["off"]).0);
    assert_eq!(allowed(&settings), [folders.as_str()]);
}

#[test]
fn a_folder_that_takes_longer_than_the_hook_has_is_ready_at_the_next_call() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let slow = "#!/bin/sh\nwhile [ ! -f \"$HOME/go\" ]; do sleep 0.1; done\n";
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

impl Agent<'_> {
    fn next_call(&self, folder: &Path) -> String {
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
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let two = world.agent("0b0b0b0b-2222-4222-8222-000000000002");
    let (mine, theirs) = (one.sent_away(), two.sent_away());
    for (agent, folder, file, text) in [
        (&one, &mine, "a.txt", "a\n"),
        (&two, &theirs, "bad.txt", "BROKEN\n"),
        (&one, &mine, "b.txt", "b\n"),
        (&two, &theirs, "c.txt", "c\n"),
    ] {
        agent.write(&folder.join(file), text).unwrap();
        let done = agent.commits(folder, file);
        assert!(done.contains("is on the line."), "{done}");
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
    let mut told = String::new();
    support::wait_for("the author to hear", LIMIT, || {
        told += &two
            .tool(&person, "Bash", &json!({"command": "ls"}), || ())
            .unwrap();
        let heard = told.contains("bad.txt").then_some(());
        heard.ok_or_else(|| world.lander_said())
    });
    assert!(
        told.contains("fails the check and is off the line: "),
        "{told}"
    );
    assert!(
        told.contains("BROKEN") || told.contains("error: broken"),
        "{told}"
    );
    assert!(!one.next_call(&mine).contains("bad.txt"));
    assert_eq!(held(&person), before);

    let back = told
        .split("line back ")
        .nth(1)
        .unwrap()
        .split('`')
        .next()
        .unwrap();
    let (whole, text) = world.line(&theirs, &["back", back]);
    assert!(whole, "{text}");
    two.write(&theirs.join("bad.txt"), "repaired\n").unwrap();
    two.commits(&theirs, "bad.txt");
    world.lands("the repaired piece to land", "bad.txt");
}

#[test]
fn pieces_of_a_folder_deleted_by_hand_still_land_and_the_author_still_hears() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = one.sent_away();
    world.during("while [ ! -f \"$HOME/go\" ]; do sleep 0.1; done\n");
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
    support::wait_for("the entry of the folder to go", LIMIT, || {
        let left = entries();
        (!left.contains(name)).then_some(()).ok_or(left)
    });
    git(&world.person(), &["gc", "-q", "--prune=now"]);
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
fn the_author_hears_of_a_clash_and_of_a_line_that_is_held() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent("0a0a0a0a-1111-4111-8111-000000000001");
    let mine = one.sent_away();
    let hears = |what: &str| {
        let mut told = String::new();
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
    one.commits(&mine, "shared.txt");
    hears("it clashes in shared.txt");

    world.during("if ls work-*.txt; then echo 'error: no compiler'; exit 1; fi\n");
    world.lands("the stranger's piece to land", "a stranger's");
    for file in ["work-a.txt", "work-b.txt"] {
        one.write(&mine.join(file), "x\n").unwrap();
        one.commits(&mine, file);
    }
    hears("so nothing lands: error: no compiler");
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

#[test]
fn a_commit_hook_of_the_persons_own_stays_as_it_is() {
    let world = World::new();
    let hook = world.person().join(".git/hooks/post-commit");
    support::write_executable(hook.clone(), "#!/bin/sh\necho theirs\n");
    let written = fs::read_to_string(&hook).unwrap();
    let (on, text) = world.line(&world.person(), &["on"]);
    assert_eq!(fs::read_to_string(&hook).unwrap(), written);
    assert!(on || text.contains("line follow"), "{text}");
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
