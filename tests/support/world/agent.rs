use std::{
    path::PathBuf,
    process::{Command, Output, Stdio},
};

use serde_json::{Value, json};

use super::{super::hook_command, HookRun, World, hermetic};

pub const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
pub const BOB: &str = "00000000-0000-4000-8000-00000000000b";
pub const CAROL: &str = "00000000-0000-4000-8000-00000000000c";
pub const DAVE: &str = "00000000-0000-4000-8000-00000000000d";

#[derive(Clone)]
pub struct Agent<'w> {
    world: &'w World,
    vendor: &'static str,
    session: String,
    below: Option<String>,
    checkout: String,
    host: Option<u32>,
}

impl World {
    pub fn claude(&self, session: &str) -> Agent<'_> {
        self.agent("claude-code", session)
    }
    pub fn codex(&self, session: &str) -> Agent<'_> {
        self.agent("codex", session)
    }
    pub fn agent(&self, vendor: &'static str, session: &str) -> Agent<'_> {
        Agent {
            world: self,
            vendor,
            session: session.into(),
            below: None,
            checkout: "work".into(),
            host: None,
        }
    }
}

impl<'w> Agent<'w> {
    pub fn subagent(&self, name: &str) -> Agent<'w> {
        let below = Some(name.into());
        Agent {
            below,
            ..self.clone()
        }
    }
    pub fn at(&self, name: &str) -> Agent<'w> {
        let checkout = name.into();
        Agent {
            checkout,
            ..self.clone()
        }
    }
    pub fn hosted_by(&self, pid: u32) -> Agent<'w> {
        let host = Some(pid);
        Agent {
            host,
            ..self.clone()
        }
    }
    pub fn id(&self) -> String {
        match &self.below {
            Some(below) => format!("{}.{}.{below}", self.vendor, self.session),
            None => format!("{}.{}", self.vendor, self.session),
        }
    }
    pub fn root(&self) -> PathBuf {
        self.world.base.join(&self.checkout)
    }
    pub fn path(&self, file: &str) -> PathBuf {
        self.root().join(file)
    }
    pub fn text(&self, file: &str) -> String {
        std::fs::read_to_string(self.path(file)).unwrap()
    }
    #[track_caller]
    pub fn hook(&self, name: &str, fields: Value) -> HookRun {
        let root = self.root();
        let mut event = json!({
            "session_id": self.session, "cwd": root, "hook_event_name": name,
        });
        if self.vendor == "codex" {
            event["turn_id"] = json!("turn");
        }
        if let Some(below) = &self.below {
            event["agent_id"] = json!(below);
            event["agent_type"] = json!("general-purpose");
        }
        let fields = fields.as_object().unwrap().clone();
        event.as_object_mut().unwrap().extend(fields);
        let (state, id) = (self.world.state_dir(), &self.checkout);
        let mut command = hook_command(&state, self.vendor, id, &root, &[]);
        if let Some(host) = self.host {
            command.env("LANGSPAN_TEST_HOST_PID", host.to_string());
        }
        HookRun::of(&mut command, &event)
    }
    #[track_caller]
    pub fn starts(&self) -> HookRun {
        self.hook("SessionStart", json!({"source": "startup"}))
    }
    #[track_caller]
    pub fn prompted(&self, prompt: &str) -> HookRun {
        self.hook("UserPromptSubmit", json!({"prompt": prompt}))
    }
    #[track_caller]
    pub fn ends(&self) {
        let run = self.hook("SessionEnd", json!({"reason": "other"}));
        assert_eq!(run.coverage, "session_ended", "{run:?}");
    }
    #[track_caller]
    pub fn tool(&self, phase: &str, call: &str, tool: &str, input: &Value) -> HookRun {
        let mut fields = json!({"tool_name": tool, "tool_use_id": call, "tool_input": input});
        if phase != "PreToolUse" {
            fields["tool_response"] = match (self.vendor, tool) {
                ("codex", "apply_patch") => json!("Success. Updated the following files:\n"),
                ("codex", _) => json!(""),
                (_, "Bash") => json!({"stdout": "", "stderr": "", "interrupted": false}),
                _ => json!({"filePath": input["file_path"]}),
            };
        }
        self.hook(phase, fields)
    }
    #[track_caller]
    pub fn reads(&self, file: &str) -> HookRun {
        let input = json!({"file_path": self.path(file)});
        let run = self.tool("PostToolUse", &self.world.call_id(), "Read", &input);
        assert_eq!(run.coverage, "read_recorded", "{run:?}");
        run
    }
    pub fn change(&self, file: &str, old: Option<&str>, new: &str) -> (&'static str, Value) {
        let path = self.path(file);
        if self.vendor != "codex" {
            return match old {
                Some(old) => {
                    let input = json!({"file_path": path, "old_string": old, "new_string": new});
                    ("Edit", input)
                }
                None => ("Write", json!({"file_path": path, "content": new})),
            };
        }
        let before = std::fs::read_to_string(&path).ok();
        let lines = |sign: char, text: &str| -> String {
            text.lines().map(|line| format!("{sign}{line}\n")).collect()
        };
        let body = match old.or(before.as_deref()) {
            Some(old) => {
                let (old, new) = (lines('-', old), lines('+', new));
                format!("*** Update File: {file}\n@@\n{old}{new}")
            }
            None => format!("*** Add File: {file}\n{}", lines('+', new)),
        };
        let patch = format!("*** Begin Patch\n{body}*** End Patch");
        ("apply_patch", json!({"command": patch}))
    }
    #[track_caller]
    pub fn asks_to_write(&self, file: &str) -> HookRun {
        let (tool, input) = self.change(file, None, "never written\n");
        self.tool("PreToolUse", &self.world.call_id(), tool, &input)
    }
    #[track_caller]
    pub fn edits(&self, file: &str, old: &str, new: &str) -> HookRun {
        let after = |text: &str| {
            assert!(text.contains(old), "{file} lacks {old:?}");
            text.replacen(old, new, 1)
        };
        self.changes(file, self.change(file, Some(old), new), after)
    }
    #[track_caller]
    pub fn writes(&self, file: &str, content: &str) -> HookRun {
        let after = |_: &str| content.to_owned();
        self.changes(file, self.change(file, None, content), after)
    }
    #[track_caller]
    pub fn reads_and_writes(&self, file: &str, content: &str) {
        if self.path(file).is_file() {
            self.reads(file);
        }
        self.writes(file, content).admitted();
    }
    #[track_caller]
    fn changes(
        &self,
        file: &str,
        (tool, input): (&str, Value),
        after: impl FnOnce(&str) -> String,
    ) -> HookRun {
        let (path, call) = (self.path(file), self.world.call_id());
        let pre = self.tool("PreToolUse", &call, tool, &input);
        if pre.coverage != "admitted" {
            return pre;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, after(&text)).unwrap();
        let post = self.tool("PostToolUse", &call, tool, &input);
        assert_eq!(post.coverage, "observed", "{post:?}");
        pre
    }
    #[track_caller]
    pub fn bash(&self, phase: &str, call: &str, command: &str) -> HookRun {
        let input = json!({"command": command, "description": "test command"});
        self.tool(phase, call, "Bash", &input)
    }
    #[track_caller]
    pub fn runs(&self, command: &str) -> ShellRun {
        self.runs_with(command, &[])
    }
    #[track_caller]
    pub fn runs_with(&self, command: &str, env: &[(&str, &str)]) -> ShellRun {
        let call = self.world.call_id();
        let pre = self.bash("PreToolUse", &call, command);
        if pre.coverage.starts_with("denied") {
            return ShellRun { pre, ran: None };
        }
        let output = hermetic(&mut Command::new("/bin/sh"))
            .args(["-c", command])
            .current_dir(self.root())
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let post = self.bash("PostToolUse", &call, command);
        let ran = Some((output, post));
        ShellRun { pre, ran }
    }
    #[track_caller]
    pub fn langspan(&self, args: &str) -> Output {
        self.runs(&self.world.command(args)).output()
    }
    #[track_caller]
    pub fn commits_mine(&self, message: &str, args: &str) -> Output {
        self.langspan(&format!("commit --mine -m '{message}' {args}"))
    }
}

#[derive(Debug)]
pub struct ShellRun {
    pub pre: HookRun,
    pub ran: Option<(Output, HookRun)>,
}

impl ShellRun {
    #[track_caller]
    pub fn output(self) -> Output {
        let Self { pre, ran } = self;
        ran.unwrap_or_else(|| panic!("refused: {pre:?}")).0
    }
    #[track_caller]
    pub fn after(self) -> HookRun {
        let Self { pre, ran } = self;
        let (output, post) = ran.unwrap_or_else(|| panic!("refused: {pre:?}"));
        assert!(output.status.success(), "{output:?}");
        post
    }
    #[track_caller]
    pub fn refused(self) -> String {
        assert!(self.ran.is_none(), "it ran: {self:?}");
        self.pre.reason()
    }
}

pub fn said(output: &Output) -> String {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    text(&output.stdout) + &text(&output.stderr)
}

#[track_caller]
pub fn json_of(output: &Output) -> Value {
    assert!(output.status.success(), "{}", said(output));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[track_caller]
pub fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }
}

#[track_caller]
pub fn lacks(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(!text.contains(part), "{part:?} is in:\n{text}");
    }
}
