mod agent;
mod mcp;

use std::{
    borrow::Borrow,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde_json::{Value, json};

use langspan::protocol::Request;
use langspan_core::{Command, Event, Outcome, State};

pub use agent::*;
pub use mcp::*;

use super::{coordinator_with, git, hook_command, hook_output, process::Owned, wait_for};

/// Twenty numbered lines, so that edits near the top and near the bottom are
/// separate hunks.
pub fn numbered() -> String {
    (1..=20).map(|n| format!("line {n}\n")).collect()
}

/// A checkout and the coordinator that watches it, in one scratch directory:
/// the checkout in `work`, the coordinator's files in `state`.
///
/// `World::files(..).committed().started(&[])` is the usual one. A test that
/// needs more on disk before the coordinator starts (a linked worktree, a
/// `config.json`) puts it there between two of these steps.
///
/// Dropping it, also when the test fails, stops the coordinator and then
/// removes the directory.
pub struct World {
    pub base: PathBuf,
    daemon: Option<Owned>,
    /// The process the hooks take as the host they run in; none by default.
    pub host: Option<u32>,
    calls: AtomicU64,
}

impl World {
    /// `files`, as (path, text), in a plain directory; no Git yet.
    pub fn files(prefix: &str, files: &[(&str, impl AsRef<str>)]) -> Self {
        let world = Self {
            base: super::scratch_dir(prefix),
            daemon: None,
            host: None,
            calls: AtomicU64::new(0),
        };
        std::fs::create_dir(world.work()).unwrap();
        for (path, text) in files {
            let path = world.work().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text.as_ref()).unwrap();
        }
        world
    }
    /// Makes the directory a Git repository with one commit of every file.
    pub fn committed(self) -> Self {
        let work = self.work();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        git(&work, &["add", "--all"]);
        git(&work, &["commit", "--quiet", "-m", "start"]);
        self
    }
    /// Gives the repository its owner's identity, for a commit LangSpan makes
    /// itself: it does not read the machine's configuration.
    pub fn owned(self) -> Self {
        let work = self.work();
        git(&work, &["config", "user.name", "Owner"]);
        git(&work, &["config", "user.email", "owner@example.invalid"]);
        self
    }
    /// Pushes `main` to a bare repository at `BASE/hub.git`, its `origin`.
    pub fn published(self) -> Self {
        let hub = self.base.join("hub.git");
        let hub = hub.to_str().unwrap();
        git(
            &self.base,
            &["init", "--quiet", "--bare", "-b", "main", hub],
        );
        git(&self.work(), &["remote", "add", "origin", hub]);
        git(&self.work(), &["push", "--quiet", "-u", "origin", "main"]);
        self
    }
    /// Starts the coordinator, with `env` added to its environment.
    #[track_caller]
    pub fn started(mut self, env: &[(&str, &str)]) -> Self {
        self.start(env);
        self
    }
    /// As [`World::started`], for a test that starts it later or again.
    #[track_caller]
    pub fn start(&mut self, env: &[(&str, &str)]) {
        self.stop();
        self.daemon = Some(coordinator_with(&self.state_dir(), env));
    }
    /// Kills the coordinator as a crash would and starts it again.
    #[track_caller]
    pub fn restart(&mut self) {
        self.start(&[]);
    }
    /// `git ARGS` in the checkout.
    #[track_caller]
    pub fn git(&self, args: &[&str]) -> String {
        git(&self.work(), args)
    }
    /// `langspan ARGS` for this coordinator, as a shell command.
    pub fn command(&self, args: &str) -> String {
        let program = super::langspan_executable();
        let (program, state) = (program.display(), self.state_dir());
        format!("'{program}' --state-dir '{}' {args}", state.display())
    }
    /// Kills the coordinator; the directory stays.
    pub fn stop(&mut self) {
        self.daemon = None;
    }
    pub fn daemon_pid(&self) -> u32 {
        self.daemon.as_ref().expect("a coordinator").id()
    }
    pub fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    pub fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }
    /// A tool call ID no other call in this world has.
    pub fn call_id(&self) -> String {
        format!("call-{}", self.calls.fetch_add(1, Ordering::Relaxed))
    }
    pub fn mcp(&self) -> Mcp {
        Mcp::of(&self.state_dir())
    }
    /// `langspan --state-dir STATE ARGS`: exit code, stdout and stderr.
    pub fn cli(&self, args: &[&str]) -> (i32, String, String) {
        let output = std::process::Command::new(super::langspan_executable())
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state_dir())
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
    /// The outcome `langspan ARGS --json` prints; the command must succeed.
    #[track_caller]
    pub fn json(&self, args: &[&str]) -> Value {
        let (code, stdout, stderr) = self.cli(&[args, &["--json"]].concat());
        assert_eq!(code, 0, "{stdout}{stderr}");
        serde_json::from_str::<Value>(&stdout).unwrap()["outcome"].take()
    }
    /// The coordinator's answer to `command`.
    #[track_caller]
    pub fn ask(&self, id: &str, command: Command) -> Outcome {
        let request = Request::new(id, command);
        langspan::ipc::client::call(&self.state_dir(), &request)
            .unwrap()
            .outcome
    }
    /// The state `langspan status` shows.
    #[track_caller]
    pub fn state(&self) -> State {
        match self.ask("read", Command::Status) {
            Outcome::Status { state, .. } => state,
            other => panic!("{other:?}"),
        }
    }
    /// Every recorded event, read page by page.
    #[track_caller]
    pub fn events(&self) -> Vec<Event> {
        let (mut all, mut after, limit) = (Vec::new(), 0, 1000);
        loop {
            let page = match self.ask("read", Command::Events { after, limit }) {
                Outcome::Events { events } => events,
                other => panic!("{other:?}"),
            };
            let Some(last) = page.last() else {
                return all;
            };
            after = last.seq;
            all.extend(page.into_iter().map(|event| event.event));
        }
    }
    /// `langspan workspace add`. A hook registers its own workspace, so only
    /// a test that needs one before its first hook calls this.
    #[track_caller]
    pub fn register(&self, workspace: &str, root: &Path) {
        let (root, request) = (root.to_str().unwrap(), format!("add-{workspace}"));
        let args = [
            "workspace",
            "add",
            workspace,
            root,
            "--request-id",
            &request,
        ];
        let (code, stdout, stderr) = self.cli(&args);
        assert_eq!(code, 0, "{stdout}{stderr}");
    }
    /// Waits until the index of workspace `work` holds `files` source files,
    /// each at its current content. `symbol` is a name to look up in it.
    #[track_caller]
    pub fn wait_for_index(&self, symbol: &str, files: usize) {
        wait_for("the index to be current", Duration::from_secs(60), || {
            let reply = self.json(&["graph", "references", "work", symbol]);
            let coverage = &reply["coverage"];
            if coverage["current_files"] == files && coverage["indexable_files"] == files {
                return Ok(());
            }
            Err(format!("{reply:#}"))
        });
    }
    /// One hook of `vendor` in workspace `work`.
    #[track_caller]
    pub fn hook(&self, vendor: &str, event: impl Borrow<Value>) -> HookRun {
        self.hook_with(vendor, &[], event)
    }
    /// As [`World::hook`], with the options `extra` on the hook's command line.
    #[track_caller]
    pub fn hook_with(&self, vendor: &str, extra: &[&str], event: impl Borrow<Value>) -> HookRun {
        let (state, work) = (self.state_dir(), self.work());
        let mut command = hook_command(&state, vendor, "work", &work, extra);
        if let Some(host) = self.host {
            command.env("LANGSPAN_TEST_HOST_PID", host.to_string());
        }
        HookRun::of(&mut command, event.borrow())
    }
    /// The event Claude Code sends in `phase` of one tool call.
    pub fn tool_event(
        &self,
        session: &str,
        phase: &str,
        call: &str,
        tool: &str,
        input: Value,
    ) -> Value {
        json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": phase,
            "tool_name": tool, "tool_use_id": call, "tool_input": input,
        })
    }
    /// `phase` of one Claude Code `Bash` call that prints nothing.
    #[track_caller]
    pub fn claude_bash(&self, session: &str, phase: &str, call: &str, command: &str) -> HookRun {
        let input = json!({"command": command, "description": "test command"});
        let mut event = self.tool_event(session, phase, call, "Bash", input);
        event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
        self.hook("claude-code", event)
    }
    /// `session` submits `text` in Claude Code.
    #[track_caller]
    pub fn claude_prompts(&self, session: &str, text: &str) -> HookRun {
        let event = json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "UserPromptSubmit", "prompt": text,
        });
        self.hook("claude-code", event)
    }
    /// `session` has read `file` with Claude Code's `Read`.
    #[track_caller]
    pub fn claude_reads(&self, session: &str, call: &str, file: &str) -> HookRun {
        let input = json!({"file_path": self.work().join(file)});
        let mut event = self.tool_event(session, "PostToolUse", call, "Read", input);
        event["tool_response"] = json!({"type": "text"});
        let run = self.hook("claude-code", event);
        assert_eq!(run.coverage, "read_recorded", "Read of {file}: {run:?}");
        run
    }
    /// `session` writes `file` with Claude Code's `Write`, from the admission
    /// to the observed result, whose hook is returned. It reads a file that
    /// exists first: a write of one the session has never seen is refused once.
    #[track_caller]
    pub fn claude_writes(&self, session: &str, call: &str, file: &str, content: &str) -> HookRun {
        let path = self.work().join(file);
        if path.is_file() {
            self.claude_reads(session, &format!("{call}-read"), file);
        }
        let input = json!({"file_path": path, "content": content});
        let mut event = self.tool_event(session, "PreToolUse", call, "Write", input);
        let pre = self.hook("claude-code", &event);
        assert_eq!(pre.coverage, "admitted", "Write of {file}: {pre:?}");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        event["tool_response"] = json!({"filePath": path});
        let post = self.hook("claude-code", event);
        assert_eq!(post.coverage, "observed", "Write of {file}: {post:?}");
        post
    }
    /// `session` replaces the first `old` in `file` with Claude Code's `Edit`,
    /// from the admission to the observed result.
    #[track_caller]
    pub fn claude_edits(&self, session: &str, call: &str, file: &str, old: &str, new: &str) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        let mut event = self.tool_event(session, "PreToolUse", call, "Edit", input);
        let pre = self.hook("claude-code", &event);
        assert_eq!(pre.coverage, "admitted", "Edit of {file}: {pre:?}");
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains(old), "{file} lacks {old:?}");
        std::fs::write(&path, content.replacen(old, new, 1)).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        event["tool_response"] = json!({"filePath": path});
        let post = self.hook("claude-code", event);
        assert_eq!(post.coverage, "observed", "Edit of {file}: {post:?}");
    }
}

/// `NAME`: a [`World`] to which one file of tests adds methods of its own.
#[macro_export]
macro_rules! fixture {
    ($name:ident) => {
        struct $name($crate::support::World);
        impl std::ops::Deref for $name {
            type Target = $crate::support::World;
            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }
        impl std::ops::DerefMut for $name {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.0
            }
        }
    };
}

impl Drop for World {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// What one hook that exited 0 said.
#[derive(Debug)]
pub struct HookRun {
    /// The outcome and its explanation, from the diagnostic line on stderr.
    pub coverage: String,
    pub detail: String,
    /// The reply to the host; empty when the hook has nothing to say.
    pub stdout: String,
    pub stderr: String,
}

/// No coordinator of the person's own, and none of the machine's Git
/// configuration.
pub fn hermetic(command: &mut std::process::Command) -> &mut std::process::Command {
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
}

impl HookRun {
    /// Runs the hook `command` on `event` as an interactive session has it,
    /// away from the machine's own Git configuration. It must exit 0, and
    /// must not answer `allow`, which would skip the host's own permission
    /// prompt; only Antigravity has no other word for "no objection".
    #[track_caller]
    pub fn of(command: &mut std::process::Command, event: &Value) -> Self {
        command
            .env_remove("LANGSPAN_CAPTURE_DIR")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS);
        Self::with_git_as_set(command, event)
    }
    #[track_caller]
    pub fn with_git_as_set(command: &mut std::process::Command, event: &Value) -> Self {
        let may_allow = command.get_args().any(|arg| arg == "antigravity");
        let output = hook_output(command, event);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(may_allow || !stdout.contains("\"allow\""), "{stdout}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        Self {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            stdout,
            stderr,
        }
    }
    fn said(&self, field: &str) -> Option<String> {
        let reply: Value = serde_json::from_str(&self.stdout).ok()?;
        Some(reply["hookSpecificOutput"][field].as_str()?.to_owned())
    }
    /// The event the reply says it answers.
    pub fn event_name(&self) -> Option<String> {
        self.said("hookEventName")
    }
    /// The text the reply gives the model.
    pub fn context(&self) -> Option<String> {
        self.said("additionalContext")
    }
    /// As [`HookRun::context`], or "" when it gives none.
    pub fn told(&self) -> String {
        self.context().unwrap_or_default()
    }
    /// The permission decision, if the reply made one.
    pub fn decision(&self) -> Option<String> {
        self.said("permissionDecision")
    }
    /// The hook admitted the call and gave no reason against it.
    #[track_caller]
    pub fn admitted(&self) -> &Self {
        assert_eq!(self.coverage, "admitted", "{self:?}");
        assert_eq!(self.decision(), None, "{self:?}");
        self
    }
    /// The reason the hook refused the call as `coverage`.
    #[track_caller]
    pub fn refused(&self, coverage: &str) -> String {
        assert_eq!(self.coverage, coverage, "{self:?}");
        self.reason()
    }
    /// The refusal of an edit based on a version of the file that is gone.
    #[track_caller]
    pub fn stale(&self) -> String {
        self.refused("denied_stale")
    }
    /// The refusal of a file another session holds.
    #[track_caller]
    pub fn held(&self) -> String {
        self.refused("denied")
    }
    /// The reason the hook refused the call; it must have refused it.
    #[track_caller]
    pub fn reason(&self) -> String {
        assert_eq!(self.decision().as_deref(), Some("deny"), "{self:?}");
        self.said("permissionDecisionReason").unwrap()
    }
}
