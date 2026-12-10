use super::*;

pub(super) const CLAUDE_LEAD: &str = "The Claude Code lead starts with built-in tools limited to Bash, Glob, Grep and Read; the mechanism is verified in print mode only, and its effect on MCP tools is unverified. Its shell stays for langspan commands; your Claude Code permissions decide any other command.";
pub(super) const CLAUDE_LEAD_ARGS: &[&str] = &[
    "--tools",
    "Bash,Glob,Grep,Read",
    "--disallowedTools",
    "ListAgents",
    "SendMessage",
    "Task",
    "Agent",
    "Workflow",
    "ToolSearch",
    "WebSearch",
    "WebFetch",
    "RemoteTrigger",
    "ScheduleWakeup",
    "CronCreate",
    "CronDelete",
    "CronList",
    "PushNotification",
    "Monitor",
    "TaskStop",
    "EnterWorktree",
    "ExitWorktree",
    "DesignSync",
    "McpTaskCheck",
    "NotebookEdit",
    "Edit",
    "Write",
];
pub(super) const CODEX_LEAD: &str = "LangSpan can't remove a Codex lead's edit and shell tools: Codex's workspace-write sandbox also blocks LangSpan's socket, and no other Codex setting is verified. LangSpan's hooks refuse the lead's edits and named shell writes of files the repository keeps, naming a worker to hand them to; other shell commands can still change files.";
pub(super) const AGY_LEAD: &str = "LangSpan can't remove an Antigravity lead's edit and shell tools: no Antigravity setting that removes them is verified. LangSpan's hooks refuse the lead's edits and named shell writes of files the repository keeps, naming a worker to hand them to; other shell commands can still change files.";

fn args(log: &[String]) -> Vec<&str> {
    log.iter()
        .filter_map(|line| line.strip_prefix("arg="))
        .collect()
}

#[test]
fn a_claude_code_lead_starts_without_work_tools_and_a_member_keeps_them() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let launched = f.start(&["claude-code".into()], &f.env()).unwrap();
    support::wait_until("both panes log argv", Duration::from_secs(10), || {
        f.claude_logs().len() == 2
    });
    let logs = f.claude_logs();
    let log = |member: &LaunchedMember| {
        let uuid = member.session_id.strip_prefix("claude-code.").unwrap();
        logs.iter()
            .find(|log| log.contains(&format!("arg={uuid}")))
            .unwrap()
    };
    let (lead, member) = (&launched.members[0], &launched.members[1]);
    assert!(lead.lead && !member.lead);
    let settings = launched.settings.to_str().unwrap();
    let uuid = |m: &LaunchedMember| m.session_id["claude-code.".len()..].to_owned();
    let lead_uuid = uuid(lead);
    let mut expected = vec!["--session-id", &lead_uuid, "--settings", settings];
    expected.extend(CLAUDE_LEAD_ARGS);
    assert_eq!(args(log(lead)), expected);
    assert_eq!(
        args(log(member)),
        ["--session-id", &uuid(member), "--settings", settings]
    );
    assert_eq!(launched.notices, [CLAUDE_LEAD]);
}

#[test]
fn a_codex_lead_keeps_its_command_and_says_its_tools_stay() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    let mut hooks = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let out = support::in_home(&mut hooks, &f.home())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state())
        .args(["hooks", "install", "codex", "--workspace"])
        .arg(f.workspace())
        .arg("--root")
        .arg(f.root())
        .arg("--apply")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/evidence/swarm-host-codex/replay.py");
    support::write_executable(
        f.base.join("bin/codex"),
        format!(
            "#!/bin/sh\nLANGSPAN_AUTOSTART=off exec python3 -I -B {} --host \"$@\"\n",
            langspan::install::quote(script.to_str().unwrap())
        ),
    );
    let codex = f.home().join(".codex");
    fs::create_dir_all(&codex).unwrap();
    fs::write(
        codex.join("config.toml"),
        "sandbox_mode = \"danger-full-access\"",
    )
    .unwrap();
    let (root, state, workspace) = (f.root(), f.state(), f.workspace());
    let launch = swarm::start_with(
        &StartRequest {
            state_dir: &state,
            workspace_id: &workspace,
            root: &root,
            exe: Path::new(env!("CARGO_BIN_EXE_langspan")),
            lead: "codex",
            with: &[],
            size: (200, 50),
        },
        &f.env(),
    )
    .unwrap();
    assert_eq!(
        launch.notices,
        ["not verified with Codex 9.9.9", CODEX_LEAD]
    );
    support::wait_until("Codex pane argv", Duration::from_secs(8), || {
        fs::read(f.root().join("pane-command"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|command| command[0] == serde_json::json!(["--no-daemon"]))
    });
}

#[test]
fn an_antigravity_lead_keeps_its_command_and_says_its_tools_stay() {
    super::workspace::agy_launch("antigravity", "1.5.25", &[AGY_LEAD]);
}
