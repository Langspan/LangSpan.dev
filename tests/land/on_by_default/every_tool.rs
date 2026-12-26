use super::*;
use std::path::Path;

const NEWS: &str = "Landing is off until the person agrees to it";

struct Tool<'a> {
    world: &'a World,
    name: &'a str,
    folders: Vec<PathBuf>,
}

impl World {
    fn tool<'a>(&'a self, name: &'a str) -> Tool<'a> {
        let folders = vec![self.person()];
        let world = self;
        Tool {
            world,
            name,
            folders,
        }
    }
}

impl Tool<'_> {
    fn hears(&self, event: &str, more: Value) -> String {
        let mut hook = self
            .world
            .command(support::langspan_executable(), &self.folders[0]);
        let (words, mut all) = match self.name {
            "grok" => (
                ["claude-code", "--caller", "grok"],
                json!({"session_id": ONE, "cwd": self.folders[0], "hook_event_name": event}),
            ),
            _ => (
                ["antigravity", "--event", event],
                json!({"conversationId": ONE, "workspacePaths": self.folders}),
            ),
        };
        hook.arg("hook").args(words).args(["--budget-ms", "4000"]);
        let more = more.as_object().unwrap().clone();
        all.as_object_mut().unwrap().extend(more);
        String::from_utf8(support::hook_output(&mut hook, &all).stdout).unwrap()
    }

    fn starts(&self) -> String {
        self.hears("SessionStart", json!({"source": "new"}))
    }

    fn goes_on(&self, call: u64) -> String {
        self.hears(
            "PreInvocation",
            json!({"invocationNum": call, "lastUserInput": "go on"}),
        )
    }

    fn writes(&self, at: &Path) -> String {
        let file = at.join("mine.txt");
        let call = match self.name {
            "grok" => json!({"tool_name": "write", "tool_use_id": "call-1",
                "tool_input": {"file_path": file, "content": "x\n"}}),
            _ => json!({"stepIdx": 1, "toolCall": {"name": "write_to_file", "args": {
                "TargetFile": file, "Overwrite": true, "CodeContent": "x\n"}}}),
        };
        self.hears("PreToolUse", call)
    }

    fn reads(&self, call: &str) -> String {
        let file = self.world.person().join("shared.txt");
        let read = json!({"tool_name": "read_file", "tool_use_id": call,
            "tool_input": {"target_file": file}, "tool_response": {"FileContent": {}}});
        self.hears("PostToolUse", read)
    }
}

#[test]
fn grok_build_or_antigravity_alone_gets_its_own_copy_and_its_commit_lands() {
    for (name, is_new) in [
        ("grok", true),
        ("antigravity", true),
        ("antigravity", false),
    ] {
        let world = World::new();
        let _daemon = world.coordinator();
        world.person_agrees_to_setup();
        let before = held(&world.person());
        let tool = world.tool(name);
        match is_new {
            true => tool.starts(),
            false => tool.goes_on(0),
        };
        let first = tool.writes(&world.person());
        assert!(first.contains("our own folder"), "{name}: {first}");
        support::wait_until("the line to start by itself", LIMIT, || {
            world.lines_on() == 1
        });
        let refusal = tool.writes(&world.person());
        let folder = refusal.split("It is ready: ").nth(1).expect(&refusal);
        let folder = Path::new(folder.split(' ').next().unwrap());
        fs::write(folder.join("mine.txt"), "x\n").unwrap();
        git(folder, &["add", "mine.txt"]);
        let mut commit = world.command("git", folder);
        let (made, text) = said(commit.args(["commit", "-m", "mine.txt"]));
        assert!(made, "{text}");
        world.lands("the piece to land", "mine.txt");
        assert_eq!(held(&world.person()), before);
    }
}

#[test]
fn announced_folder_is_left_to_the_checkout_refusal_in_antigravity() {
    let world = World::new();
    world.on();
    let tool = world.tool("antigravity");
    for reply in [tool.starts(), tool.goes_on(0)] {
        assert!(
            !reply.contains("make every change in your own folder"),
            "{reply}"
        );
    }
    assert!(tool.writes(&world.person()).contains("It is ready:"));
}

#[test]
fn antigravity_with_two_projects_open_starts_landing_in_both() {
    let world = World::new();
    let _daemon = world.coordinator();
    world.person_agrees_to_setup();
    let mut tool = world.tool("antigravity");
    tool.folders.push(world.cloned("hub", "second"));
    tool.starts();
    support::wait_until("both lines to start", LIMIT, || world.lines_on() == 2);
}

#[test]
fn without_a_yes_nothing_starts_and_the_news_waits_for_a_tool_that_shows_it() {
    for name in ["grok", "antigravity"] {
        let world = World::new();
        let _daemon = world.coordinator();
        world.agent_sets_up();
        let tool = world.tool(name);
        let below = json!({"rootConversationId": TWO, "agent_id": "a1"});
        assert!(!tool.hears("SessionStart", below).contains(NEWS));
        let mut told = vec![tool.starts()];
        if name == "grok" {
            assert!(!told[0].contains(NEWS), "{told:?}");
            told.extend(["call-1", "call-2"].map(|call| tool.reads(call)));
        } else {
            told.extend([0, 1, 0].map(|call| tool.goes_on(call)));
        }
        let heard = told.iter().filter(|text| text.contains(NEWS)).count();
        assert_eq!(heard, 1, "{name}: {told:?}");
        assert!(!world.agent(TWO).told.contains(NEWS));
        let written = tool.writes(&world.person());
        assert!(!written.contains("our own folder"), "{written}");
        assert!(!world.own_place().join("starting").exists());
        assert_eq!(world.lines_on(), 0);
    }
}

#[test]
fn off_holds_for_grok_build_and_antigravity_too() {
    let world = World::new();
    let _daemon = world.coordinator();
    world.person_agrees_to_setup();
    assert!(world.line(&world.person(), &["off"]).0);
    for name in ["grok", "antigravity"] {
        let tool = world.tool(name);
        tool.starts();
        let written = tool.writes(&world.person());
        assert!(written.contains("our own folder"), "{written}");
        support::wait_until("folders to start", LIMIT, || world.lines_on() == 1);
        assert!(world.place().join("off").exists());
        assert_eq!(world.on_main(), ["base"]);
    }
}
