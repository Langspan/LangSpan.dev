#![cfg(unix)]

use crate::{
    own_folders::{World, held, said},
    support::{self, Owned, git},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(60);

impl World {
    fn coordinator(&self) -> Owned {
        let state = self.base.join("state");
        let mut command = self.command(support::langspan_executable(), &self.base);
        let command = command
            .env("LANGSPAN_TEST_CLEAR_FOLDERS_MS", "500")
            .arg("daemon")
            .stdout(Stdio::null());
        let log = fs::File::create(self.base.join("daemon.stderr")).unwrap();
        let mut daemon = Owned::spawn(command.stderr(log));
        support::daemon_started(&state, &mut daemon);
        daemon
    }

    fn on(&self) {
        let (on, text) = self.line(&self.person(), &["on"]);
        assert!(on, "{text}");
    }

    fn lands(&self, what: &str, piece: &str) {
        support::wait_until(what, LIMIT, || {
            self.on_main().iter().any(|one| one == piece)
        });
    }
}

fn number(file: &Path) -> i32 {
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

struct Agent<'a> {
    world: &'a World,
    session: &'a str,
    calls: Cell<usize>,
}

impl Agent<'_> {
    fn event(&self, phase: &str, cwd: &Path, tool: &str, input: &Value) -> Value {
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

    fn write(&self, file: &Path, text: &str) -> Result<String, String> {
        let input = json!({"file_path": file, "content": text});
        if file.exists() {
            let read = json!({"file_path": file});
            self.tool(&self.world.person(), "Read", &read, || ())
                .unwrap();
        }
        let write = || fs::write(file, text).unwrap();
        self.tool(&self.world.person(), "Write", &input, write)
    }

    fn commits(&self, folder: &Path, file: &str) -> String {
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

    fn sent_away(&self) -> PathBuf {
        let refusal = self
            .write(&self.world.person().join("mine.txt"), "x\n")
            .unwrap_err();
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
    fn agent<'a>(&'a self, session: &'a str) -> Agent<'a> {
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
        .unwrap();

    fs::write(theirs.join("unfinished.txt"), "x\n").unwrap();
    for agent in [&one, &two] {
        agent.event("SessionEnd", &person, "", &json!({}));
    }
    world.lands("the piece to land", "shared.txt");
    support::wait_until("the finished folder to go", LIMIT, || !mine.exists());
    assert!(theirs.join("unfinished.txt").exists());
}

#[test]
fn switching_on_lets_claude_code_write_in_the_folders_and_off_takes_it_back() {
    let world = World::new();
    let settings = world.base.join(".claude/settings.json");
    fs::create_dir(world.base.join(".claude")).unwrap();
    fs::write(&settings, "{\n  \"model\": \"opus\"\n}\n").unwrap();
    let mut install = world.command(support::langspan_executable(), &world.base);
    let ask = ["install", "--hosts", "claude-code", "--apply", "--home"];
    let (whole, said) = said(install.args(ask).arg(&world.base));
    assert!(whole, "{said}");
    let text = fs::read_to_string(&settings).unwrap();
    world.on();
    let now: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    let allowed = &now["permissions"]["additionalDirectories"];
    assert_eq!(
        allowed,
        &json!([world.base.join("state/folders")]),
        "{now:#}"
    );
    world.on();
    assert!(world.line(&world.person(), &["off"]).0);
    assert_eq!(fs::read_to_string(&settings).unwrap(), text);
}
