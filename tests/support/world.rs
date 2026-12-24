use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde_json::{Value, json};

use super::{coordinator_with, git, hook_command, hook_output, process::Owned, wait_for};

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
    calls: AtomicU64,
}

impl World {
    /// `files`, as (path, text), in a plain directory; no Git yet.
    pub fn files(prefix: &str, files: &[(&str, impl AsRef<str>)]) -> Self {
        let world = Self {
            base: super::scratch_dir(prefix),
            daemon: None,
            calls: AtomicU64::new(0),
        };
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
        git(&work, &["commit", "--quiet", "-m", "first"]);
        self
    }
    /// Starts the coordinator, with `env` added to its environment.
    #[track_caller]
    pub fn started(mut self, env: &[(&str, &str)]) -> Self {
        self.daemon = Some(coordinator_with(&self.state_dir(), env));
        self
    }
    /// Kills the coordinator; the directory stays.
    pub fn stop(&mut self) {
        self.daemon = None;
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
            let (_, text, _) = self.cli(&["graph", "references", "work", symbol, "--json"]);
            let reply: Value = serde_json::from_str(&text).unwrap();
            let coverage = &reply["outcome"]["coverage"];
            if coverage["current_files"] == files && coverage["indexable_files"] == files {
                return Ok(());
            }
            Err(format!("{reply:#}"))
        });
    }
    /// One hook of `vendor` in workspace `work`.
    #[track_caller]
    pub fn hook(&self, vendor: &str, event: Value) -> HookRun {
        let (state, work) = (self.state_dir(), self.work());
        hook_run(&state, vendor, "work", &work, &[], &event)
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
    /// `session` writes `file` with Claude Code's `Write`, from the admission
    /// to the observed result. It reads a file that exists first: a write of
    /// one the session has never seen is refused once.
    #[track_caller]
    pub fn claude_writes(&self, session: &str, call: &str, file: &str, content: &str) {
        let path = self.work().join(file);
        let step = |phase: &str, call: &str, tool: &str, input: Value, coverage: &str| {
            let mut event = self.tool_event(session, phase, call, tool, input);
            if phase == "PostToolUse" {
                event["tool_response"] = json!({"filePath": path});
            }
            let run = self.hook("claude-code", event);
            assert_eq!(run.coverage, coverage, "{phase} {tool} of {file}: {run:?}");
        };
        if path.is_file() {
            let read = json!({"file_path": path});
            let call = format!("{call}-read");
            step("PostToolUse", &call, "Read", read, "read_recorded");
        }
        let write = json!({"file_path": path, "content": content});
        step("PreToolUse", call, "Write", write.clone(), "admitted");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        step("PostToolUse", call, "Write", write, "observed");
    }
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

/// Runs one hook as [`super::hook_call`] does, away from the machine's own
/// Git configuration. It must exit 0, and must not answer `allow`, which
/// would skip the host's own permission prompt; only Antigravity has no
/// other word for "no objection".
#[track_caller]
pub fn hook_run(
    state_dir: &Path,
    vendor: &str,
    workspace: &str,
    root: &Path,
    extra: &[&str],
    event: &Value,
) -> HookRun {
    let mut command = hook_command(state_dir, vendor, workspace, root, extra);
    command
        .env_remove("LANGSPAN_CAPTURE_DIR")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let output = hook_output(&mut command, event);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        vendor == "antigravity" || !stdout.contains("\"allow\""),
        "{stdout}"
    );
    let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    HookRun {
        coverage: diagnostic["coverage"].as_str().unwrap().into(),
        detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
        stdout,
        stderr,
    }
}

impl HookRun {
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
    /// The permission decision, if the reply made one.
    pub fn decision(&self) -> Option<String> {
        self.said("permissionDecision")
    }
    /// The reason the hook refused the call; it must have refused it.
    #[track_caller]
    pub fn reason(&self) -> String {
        assert_eq!(self.decision().as_deref(), Some("deny"), "{self:?}");
        self.said("permissionDecisionReason").unwrap()
    }
}
