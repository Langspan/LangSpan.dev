use crate::support;
use support::{ALICE, BOB, HookRun, World, git};

use langspan_core::Event;
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};

const WAIT: Duration = Duration::from_secs(60);
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        let world = World::files("ls-looks", &[("a.txt", "one\n")]).committed();
        Fixture(world.started(&[("LANGSPAN_TEST_SCAN_EVERY_MS", "200")]))
    }

    fn own(&self) -> PathBuf {
        self.state_dir().join("folders/work-1/bob")
    }

    fn in_own(&self, vendor: &str, name: &str, fields: Value) -> HookRun {
        let (state, root) = (self.state_dir(), self.own());
        let mut event = json!({
            "session_id": BOB, "conversationId": BOB, "cwd": root, "workspacePaths": [root],
            "hook_event_name": name, "hookEventName": name,
        });
        let fields = fields.as_object().unwrap().clone();
        event.as_object_mut().unwrap().extend(fields);
        let extra: &[&str] = match vendor {
            "antigravity" => &["--event", name],
            _ => &[],
        };
        let mut command = support::hook_command(&state, vendor, "own", &root, extra);
        HookRun::of(&mut command, &event)
    }

    fn found(&self, workspace: &str, file: &str) -> bool {
        self.events().iter().any(|event| {
            matches!(event, Event::DiskObserved { observation }
                if observation.workspace_id == workspace && observation.path == file)
        })
    }

    /// A first look says nothing of clean files, only where `HEAD` is.
    fn is_mapped(&self, workspace: &str) {
        support::wait_until("the first look", WAIT, || {
            self.events().iter().any(|event| {
                matches!(event, Event::BranchObserved { observation }
                    if observation.workspace_id == workspace && observation.branch_ref == "HEAD")
            })
        });
    }

    fn finds(&self, workspace: &str, file: &str) {
        support::wait_until(file, WAIT, || self.found(workspace, file));
    }
}

#[test]
fn a_change_past_the_host_in_the_persons_checkout_is_found() {
    let w = Fixture::new();
    w.claude(ALICE).starts();
    w.is_mapped("work");
    for file in ["editor.txt", "later.txt"] {
        fs::write(w.work().join(file), "by hand\n").unwrap();
        w.finds("work", file);
    }
}

#[test]
fn what_a_shell_call_changes_in_an_agents_folder_is_found() {
    let command = "sh write.sh";
    let claude = json!({
        "tool_name": "Bash", "tool_use_id": "unseen",
        "tool_input": {"command": command, "description": "test command"},
        "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
    });
    let antigravity = json!({
        "stepIdx": 1, "toolCall": {"name": "run_command", "args": {"CommandLine": command}},
    });
    for (vendor, run, alone) in [("claude-code", claude, 0), ("antigravity", antigravity, 1)] {
        let w = Fixture::new();
        fs::create_dir_all(w.own().parent().unwrap()).unwrap();
        let own = w.own();
        let add = ["worktree", "add", "-q", "--detach", own.to_str().unwrap()];
        git(&w.work(), &add);
        w.in_own(vendor, "SessionStart", json!({"source": "startup"}));
        w.is_mapped("own");
        let mut written = 0;
        let quiet = Duration::from_secs(1);
        let file = support::settles("the clock leaves it alone", quiet, WAIT, || {
            if written == 0 || w.found("own", &format!("shell-{written}.txt")) {
                written += 1;
                let file = own.join(format!("shell-{written}.txt"));
                fs::write(file, "by a command\n").unwrap();
            }
            format!("shell-{written}.txt")
        });
        let (tell, heard) = std::sync::mpsc::channel();
        support::relayed(&w.state_dir(), move |asked, reply| {
            let _ = tell.send(asked.contains("\"lsh1-look-"));
            reply
        });
        let after = w.in_own(vendor, "PostToolUse", run);
        assert_eq!(after.coverage, "shell_unobserved", "{vendor}: {after:?}");
        w.finds("own", &file);
        let asked = heard
            .try_iter()
            .filter(|only_to_look| *only_to_look)
            .count();
        assert_eq!(asked, alone, "{vendor}: 0 where it asks for news as well");
        if vendor == "claude-code" {
            fs::write(own.join("last.txt"), "past the host\n").unwrap();
            w.in_own(vendor, "SessionEnd", json!({"reason": "other"}));
            w.finds("own", "last.txt");
        }
    }
}

#[test]
fn news_that_comes_with_the_look_after_a_shell_call_is_confirmed_once() {
    let w = Fixture::new();
    w.claude(ALICE).starts();
    w.claude_edits(BOB, "bob-1", "a.txt", "one", "two");
    let to = format!("claude-code.{ALICE}");
    let send = ["message", "work", "Mind a.txt", "--to", &to];
    assert_eq!(w.cli(&send).0, 0);
    let (tell, heard) = std::sync::mpsc::channel();
    support::relayed(&w.state_dir(), move |asked, reply| {
        let _ = tell.send(asked.to_owned());
        reply
    });
    let count = |requests: &[String], word: &str| {
        let has = |asked: &&String| asked.contains(word);
        requests.iter().filter(has).count()
    };
    for news in [1, 0] {
        let after = w.claude_bash(
            ALICE,
            "PostToolUse",
            &format!("unseen-{news}"),
            "sh write.sh",
        );
        let text = after.context().unwrap_or_default();
        assert_eq!(text.matches("Mind a.txt").count(), news, "{after:?}");
        assert_eq!(text.contains("edited: \"a.txt\""), news == 1, "{text}");
        let asked: Vec<_> = heard.try_iter().collect();
        assert_eq!(count(&asked, "\"after_shell\":true"), 1, "{asked:?}");
        assert_eq!(count(&asked, "\"op\":\"confirm_told\""), news, "{asked:?}");
        assert_eq!(
            count(&asked, "\"op\":\"confirm_message_output\""),
            news,
            "{asked:?}"
        );
    }
}
