#![cfg(unix)]
//! `langspan install` / `uninstall` against a temporary home, and the hook
//! command they write, run as the host would run it, against a real daemon.

use crate::support;

use langspan::{hook::user_workspace_id, ipc::client, protocol::Request};
use langspan_core::{Command, Outcome};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Output, Stdio},
    time::{Duration, Instant},
};

const SESSION: &str = "00000000-0000-4000-8000-0000000000c1";

const CLAUDE_SETTINGS: &str = r#"{
  "theme": "dark",
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "/x/guard.sh"
          }
        ]
      }
    ]
  },
  "model": "m"
}
"#;
const CLAUDE_JSON: &str = r#"{
  "numStartups": 4,
  "mcpServers": {
    "docs": {
      "type": "stdio",
      "command": "npx",
      "args": [
        "-y",
        "docs"
      ]
    }
  },
  "projects": {}
}
"#;
const CODEX_HOOKS: &str = r#"{
  "description": "mine",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "say done"
          }
        ]
      }
    ]
  }
}
"#;
const CODEX_CONFIG: &str =
    "model = \"o3\"\n\n[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs\"]\n";
const CODEX_PROFILE_FILES: usize = cfg!(target_os = "macos") as usize;

struct Home {
    base: PathBuf,
    daemon: Option<Child>,
}

impl Home {
    fn new() -> Self {
        let base = support::scratch_dir("ls-user");
        fs::create_dir(base.join("home")).unwrap();
        Self { base, daemon: None }
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }
    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.home().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
    fn claude_and_codex(&self) {
        self.write(".claude/settings.json", CLAUDE_SETTINGS);
        self.write(".claude.json", CLAUDE_JSON);
        self.write(".codex/hooks.json", CODEX_HOOKS);
        self.write(".codex/config.toml", CODEX_CONFIG);
    }
    fn record_codex_hook_review(&self) {
        use sha2::{Digest, Sha256};
        let path = self
            .home()
            .join(".codex/hooks.json")
            .canonicalize()
            .unwrap();
        let installed: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut config = fs::OpenOptions::new()
            .append(true)
            .open(self.home().join(".codex/config.toml"))
            .unwrap();
        for (event, groups) in installed["hooks"].as_object().unwrap() {
            let event = match event.as_str() {
                "PreToolUse" => "pre_tool_use",
                "PostToolUse" => "post_tool_use",
                "SessionStart" => "session_start",
                "SessionEnd" => "session_end",
                "SubagentStart" => "subagent_start",
                "SubagentStop" => "subagent_stop",
                "UserPromptSubmit" => "user_prompt_submit",
                "Stop" => "stop",
                other => panic!("unexpected installed event {other}"),
            };
            for (g, group) in groups.as_array().unwrap().iter().enumerate() {
                for (h, hook) in group["hooks"].as_array().unwrap().iter().enumerate() {
                    if !hook["command"]
                        .as_str()
                        .unwrap()
                        .contains("langspan-managed:")
                    {
                        continue;
                    }
                    let mut handler = hook.clone();
                    handler["async"] = false.into();
                    let mut identity = group.clone();
                    identity["hooks"] = json!([handler]);
                    identity["event_name"] = event.into();
                    identity.sort_all_objects();
                    let hash: String = Sha256::digest(identity.to_string())
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    let key = json!(format!("{}:{event}:{g}:{h}", path.display()));
                    writeln!(
                        config,
                        "\n[hooks.state.{key}]\ntrusted_hash = \"sha256:{hash}\""
                    )
                    .unwrap();
                }
            }
        }
    }
    fn files(&self) -> Vec<(PathBuf, Option<String>)> {
        [
            ".claude/settings.json",
            ".claude.json",
            ".codex/hooks.json",
            ".codex/config.toml",
        ]
        .iter()
        .map(|relative| {
            let path = self.home().join(relative);
            let text = fs::read_to_string(&path).ok();
            (path, text)
        })
        .collect()
    }
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.home().join(file)).unwrap_or_default()
    }
    /// An install names `file` as `said`, keeps it and does the rest.
    fn stops_only(&self, file: &str, said: &str) {
        let before = self.read(file);
        let output = self.langspan(&["install", "--apply"]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let line: Value = serde_json::from_slice(&output.stderr).unwrap();
        let message = line["message"].as_str().unwrap();
        assert!(message.contains(said), "{message}");
        assert_eq!(self.read(file), before);
        for (other, ours) in [
            (".claude/settings.json", "langspan-managed:"),
            (".claude.json", "\"mcp\""),
            (".codex/hooks.json", "langspan-managed:"),
            (".codex/config.toml", "langspan-managed:"),
            (".claude/skills/langspan-land/SKILL.md", "langspan-managed:"),
            (".gitconfig", "langspan"),
        ] {
            assert!(other == file || self.read(other).contains(ours), "{other}");
        }
    }
    fn langspan(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn command(&self, args: &[&str]) -> Process {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .arg("--home")
            .arg(self.home())
            .arg("--state-dir")
            .arg(self.state_dir())
            .env_remove("CLAUDE_PROJECT_DIR");
        command
    }
    fn ok(&self, args: &[&str]) -> String {
        let output = self.langspan(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
    fn start(&mut self) {
        self.daemon = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while client::call(&self.state_dir(), &status()).is_err() {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    /// The installed command for one event, exactly as written to the file.
    fn installed_command(&self, relative: &str, event: &str) -> String {
        let settings: Value =
            serde_json::from_str(&fs::read_to_string(self.home().join(relative)).unwrap()).unwrap();
        settings["hooks"][event]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["hooks"].as_array().unwrap())
            .map(|hook| hook["command"].as_str().unwrap().to_owned())
            .find(|command| command.contains(":user:v1"))
            .unwrap()
    }
    /// Run a hook command through the shell, as the host does, with `cwd`
    /// as its working directory. Returns stdout and the logged coverage.
    fn run_hook(&self, command: &str, cwd: &Path, event: &Value) -> (String, String) {
        let mut child = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(cwd)
            .env_remove("CLAUDE_PROJECT_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap())
            .unwrap_or_else(|_| panic!("structured diagnostic expected: {stderr}"));
        (
            String::from_utf8(output.stdout).unwrap(),
            diagnostic["coverage"].as_str().unwrap().to_owned(),
        )
    }
    fn repo(&self, name: &str) -> PathBuf {
        let root = self.base.join(name);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
        let status = Process::new("git")
            .args(["init", "--quiet"])
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(status.success());
        fs::canonicalize(root).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn status() -> Request {
    Request::new("read", Command::Status)
}

fn edit(cwd: &Path, file: &Path, tool_use_id: &str) -> Value {
    json!({
        "session_id": SESSION,
        "transcript_path": "/dev/null",
        "cwd": cwd,
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": "Edit",
        "tool_input": {
            "file_path": file,
            "old_string": "a",
            "new_string": "b",
            "replace_all": false
        },
        "tool_use_id": tool_use_id,
    })
}

#[test]
#[cfg(target_os = "macos")]
fn codex_socket_profile_uses_the_clients_symlink_spelling() {
    let home = Home::new();
    let alias = home.base.join("alias");
    std::os::unix::fs::symlink(&home.base, &alias).unwrap();
    let state = alias.join("state");
    let codex = home.home().join(".codex");
    fs::create_dir(&codex).unwrap();
    let install = || {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let output = support::in_home(&mut command, &home.home())
            .env("CODEX_HOME", &codex)
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["install", "--hosts", "codex", "--apply", "--state-dir"])
            .arg(&state)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    install();
    let path = codex.join("langspan.config.toml");
    let profile = fs::read_to_string(&path).unwrap();
    let config: toml::Table = toml::from_str(&profile).unwrap();
    let sockets = config["permissions"]["langspan"]["network"]["unix_sockets"]
        .as_table()
        .unwrap();
    let socket = state.join("daemon.sock");
    let socket = socket.to_str().unwrap();
    let resolved = home.base.canonicalize().unwrap().join("state/daemon.sock");
    assert_eq!(
        sockets
            .get(resolved.to_str().unwrap())
            .and_then(toml::Value::as_str),
        Some("allow")
    );
    assert_eq!(sockets.len(), 2);
    assert_eq!(
        sockets.get(socket).and_then(toml::Value::as_str),
        Some("allow")
    );
}

#[test]
#[cfg(target_os = "macos")]
fn codex_socket_profile_allows_only_the_scratch_coordinator() {
    let home = Home::new();
    let codex = home.base.join("custom-codex");
    fs::create_dir(&codex).unwrap();
    let state = home.base.join("quoted \"state\"");
    let mut install = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let output = support::in_home(&mut install, &home.home())
        .env("CODEX_HOME", &codex)
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["install", "--hosts", "codex", "--apply", "--state-dir"])
        .arg(&state)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let profile = fs::read_to_string(codex.join("langspan.config.toml")).unwrap();
    let config: toml::Table = toml::from_str(&profile).unwrap();
    assert_eq!(config["default_permissions"].as_str(), Some("langspan"));
    assert_eq!(config["features"]["network_proxy"].as_bool(), Some(true));
    let permissions = &config["permissions"]["langspan"];
    assert_eq!(permissions["extends"].as_str(), Some(":read-only"));
    let network = &permissions["network"];
    assert_eq!(network["enabled"].as_bool(), Some(true));
    let sockets = network["unix_sockets"].as_table().unwrap();
    assert_eq!(sockets.len(), 1);
    assert_eq!(
        sockets[state.join("daemon.sock").to_str().unwrap()].as_str(),
        Some("allow")
    );
}

#[test]
#[cfg(target_os = "macos")]
fn codex_socket_profile_pins_an_empty_network_domain_list() {
    let home = Home::new();
    let codex = home.base.join("custom-codex");
    fs::create_dir(&codex).unwrap();
    let mut install = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let output = support::in_home(&mut install, &home.home())
        .env("CODEX_HOME", &codex)
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["install", "--hosts", "codex", "--apply", "--state-dir"])
        .arg(home.base.join("state"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let profile = fs::read_to_string(codex.join("langspan.config.toml")).unwrap();
    let config: toml::Table = toml::from_str(&profile).unwrap();
    let network = &config["permissions"]["langspan"]["network"];
    let domains = network.get("domains").and_then(toml::Value::as_table);
    assert_eq!(domains, Some(&toml::Table::new()), "{profile}");
}

fn program() -> PathBuf {
    fs::canonicalize(env!("CARGO_BIN_EXE_langspan")).unwrap()
}

#[test]
fn dry_run_writes_nothing_and_apply_then_uninstall_round_trips_every_file() {
    let home = Home::new();
    home.claude_and_codex();
    fs::set_permissions(
        home.home().join(".claude.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let before = home.files();

    let dry = home.ok(&["install"]);
    assert!(dry.contains("Dry run; nothing was written"), "{dry}");
    assert!(dry.contains("[mcp_servers.langspan]"), "{dry}");
    assert!(!dry.contains("numStartups"), "{dry}");
    assert!(dry.contains("only this entry changes"), "{dry}");
    assert_eq!(home.files(), before);
    assert!(!home.state_dir().exists());

    home.ok(&["install", "--apply"]);
    let installed = home.files();
    for ((path, old), (_, new)) in before.iter().zip(&installed) {
        assert_ne!(old, new, "{} was not changed", path.display());
    }
    let claude: Value = serde_json::from_str(installed[1].1.as_ref().unwrap()).unwrap();
    let keys: Vec<_> = claude.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, ["numStartups", "mcpServers", "projects"]);
    assert_eq!(claude["mcpServers"]["docs"]["command"], "npx");
    assert_eq!(
        claude["mcpServers"]["langspan"]["args"],
        json!(["mcp", "--state-dir", home.state_dir()])
    );
    let executable = claude["mcpServers"]["langspan"]["command"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(Path::new(&executable).is_file());
    assert_eq!(
        fs::metadata(home.home().join(".claude.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let toml = installed[3].1.as_ref().unwrap();
    assert!(toml.starts_with(CODEX_CONFIG), "{toml}");
    assert!(
        toml.contains(&format!("command = \"{executable}\"")),
        "{toml}"
    );
    let pre = home.installed_command(".claude/settings.json", "PreToolUse");
    assert!(
        !pre.contains("--workspace") && !pre.contains("--root"),
        "{pre}"
    );

    let again = home.ok(&["install", "--apply"]);
    assert_eq!(
        again.matches("already matches").count(),
        11 + CODEX_PROFILE_FILES,
        "{again}"
    );
    assert_eq!(home.files(), installed);

    fs::create_dir_all(home.state_dir()).unwrap();
    let dry = home.ok(&["uninstall"]);
    assert!(dry.contains("Dry run"), "{dry}");
    assert_eq!(home.files(), installed);
    home.ok(&["uninstall", "--apply"]);
    assert_eq!(
        home.files(),
        before,
        "uninstall restores every file exactly"
    );
    assert!(home.state_dir().is_dir());
    let nothing = home.ok(&["uninstall", "--apply"]);
    assert_eq!(
        nothing.matches("already matches").count(),
        4 + CODEX_PROFILE_FILES,
        "{nothing}"
    );
}

#[test]
fn default_hosts_are_those_present_and_a_refused_file_stops_no_other() {
    let home = Home::new();
    home.write(".codex/config.toml", CODEX_CONFIG);
    home.ok(&["install", "--apply"]);
    assert!(!home.home().join(".claude").exists());
    assert!(home.home().join(".codex/hooks.json").is_file());
    home.ok(&["uninstall", "--apply"]);

    let empty = Home::new();
    let output = empty.langspan(&["install"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--hosts"));

    let foreign = Home::new();
    foreign.claude_and_codex();
    foreign.write(
        ".claude.json",
        r#"{"mcpServers":{"langspan":{"command":"/somewhere/else","args":[]}}}"#,
    );
    foreign.stops_only(".claude.json", "Claude Code is without LangSpan's tools");

    let table = Home::new();
    table.claude_and_codex();
    table.write(
        ".codex/config.toml",
        "[mcp_servers.langspan]\ncommand = \"/mine\"\n",
    );
    table.stops_only(".codex/config.toml", "Codex is without LangSpan's tools");

    let linked = Home::new();
    linked.claude_and_codex();
    let target = linked.base.join("real-settings.json");
    fs::write(&target, CLAUDE_SETTINGS).unwrap();
    fs::remove_file(linked.home().join(".claude/settings.json")).unwrap();
    std::os::unix::fs::symlink(&target, linked.home().join(".claude/settings.json")).unwrap();
    linked.stops_only(
        ".claude/settings.json",
        "Claude Code is without LangSpan's hooks",
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), CLAUDE_SETTINGS);
    let purge = linked.langspan(&["uninstall", "--purge", "--apply"]);
    assert_eq!(purge.status.code(), Some(1), "{purge:?}");
    let said = String::from_utf8_lossy(&purge.stderr);
    assert!(
        said.contains("Claude Code still has LangSpan's hooks"),
        "{said}"
    );
    assert!(said.contains("a tool still calls it"), "{said}");
    assert!(
        !linked
            .read(".codex/hooks.json")
            .contains("langspan-managed")
    );
}

#[test]
fn the_installed_user_level_hook_coordinates_any_repository_by_its_cwd() {
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    home.start();
    let pre = home.installed_command(".claude/settings.json", "PreToolUse");

    let repo = home.repo("project");
    let (stdout, coverage) = home.run_hook(
        &pre,
        &repo,
        &edit(&repo.join("src"), &repo.join("src/a.rs"), "toolu_u1"),
    );
    assert_eq!((coverage.as_str(), stdout.as_str()), ("admitted", ""));
    let Outcome::Status { state, .. } = client::call(&home.state_dir(), &status()).unwrap().outcome
    else {
        panic!("status expected");
    };
    let id = user_workspace_id(&repo);
    langspan_core::validate_request_id(&id).unwrap();
    assert_eq!(id, user_workspace_id(&repo), "derived deterministically");
    assert_eq!(state.workspaces()[&id].root, repo.to_string_lossy());

    let outside = home.base.join("plain");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("x.txt"), "x\n").unwrap();
    let (stdout, coverage) = home.run_hook(
        &pre,
        &outside,
        &edit(&outside, &outside.join("x.txt"), "toolu_u2"),
    );
    assert_eq!((coverage.as_str(), stdout.as_str()), ("no_repository", ""));

    let report = home.langspan(&["doctor"]);
    let text = String::from_utf8(report.stdout).unwrap();
    assert!(!text.contains("claude-code: "), "{text}");
    assert!(!text.contains("MCP server"), "{text}");
}

impl Home {
    fn in_own_home(&self, args: &[&str]) -> Output {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home())
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .output()
            .unwrap()
    }
    fn claude_json(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.home().join(".claude.json")).unwrap())
            .unwrap()
    }
    fn hosts(&self) -> Value {
        hosts_of(&self.home(), &self.state_dir())
    }
    fn names_the_default_state_dir(&self) -> bool {
        let doctor = String::from_utf8(self.in_own_home(&["doctor"]).stdout).unwrap();
        assert!(doctor.contains("Coordinator not reachable"), "{doctor}");
        doctor
            .contains("claude-code: LangSpan's user-level entries name the default state directory")
    }
}

fn status_through_installed_entry(home: &Home) -> Value {
    let entry = home.claude_json()["mcpServers"]["langspan"].clone();
    let args: Vec<&str> = entry["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    let mut server = Process::new(entry["command"].as_str().unwrap());
    support::in_home(&mut server, &home.home())
        .env_remove("CLAUDE_CONFIG_DIR")
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_DIR", home.state_dir())
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut server = server.spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    let stdout = server.stdout.take().unwrap();
    let (lines, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)) {
            if lines.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let mut answer = |request: Value| -> Value {
        writeln!(stdin, "{request}").unwrap();
        let id = request["id"].clone();
        while !id.is_null() {
            let line = received
                .recv_timeout(Duration::from_secs(60))
                .expect("the MCP server answers within 60 s");
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["id"] == id {
                return message;
            }
        }
        Value::Null
    };
    answer(json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "lead", "version": "0"},
        },
    }));
    answer(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let reply = answer(json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "langspan_status", "arguments": {}},
    }));
    let _ = server.kill();
    let _ = server.wait();
    reply
}

#[test]
fn a_user_mcp_entry_for_the_default_state_dir_follows_langspan_state_dir() {
    let mut home = Home::new();
    home.claude_and_codex();
    let output = home.in_own_home(&["install", "--hosts", "claude-code", "--apply"]);
    assert!(output.status.success(), "{output:?}");
    home.start();

    let reply = status_through_installed_entry(&home);
    assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
    assert_eq!(
        home.claude_json()["mcpServers"]["langspan"]["args"],
        json!(["mcp"])
    );
    let settings = fs::read_to_string(home.home().join(".claude/settings.json")).unwrap();
    assert!(settings.contains(":user:v1"), "{settings}");
    assert!(!settings.contains("--state-dir"), "{settings}");
    assert!(
        !home
            .installed_command(".claude/settings.json", "PreToolUse")
            .contains("--state-dir")
    );
}

#[test]
fn an_entry_naming_the_default_state_dir_is_outdated_and_install_rewrites_it() {
    let home = Home::new();
    home.claude_and_codex();
    let output = home.in_own_home(&["install", "--hosts", "claude-code", "--apply"]);
    assert!(output.status.success(), "{output:?}");
    let installed = (home.files()[0].clone(), home.claude_json());
    assert!(!home.names_the_default_state_dir());

    let default = home.home().join(".local/state/langspan/");
    let named = langspan::install::quote(&default.to_string_lossy());
    let settings = fs::read_to_string(home.home().join(".claude/settings.json")).unwrap();
    assert!(!settings.contains("--state-dir"), "{settings}");
    let pinned = settings.replace(
        "hook claude-code",
        &format!("hook claude-code --state-dir {named}"),
    );
    assert!(pinned.contains("--state-dir"), "{pinned}");
    home.write(".claude/settings.json", &pinned);
    let mut claude = home.claude_json();
    claude["mcpServers"]["langspan"]["args"] = json!(["mcp", "--state-dir", default]);
    home.write(
        ".claude.json",
        &serde_json::to_string_pretty(&claude).unwrap(),
    );
    assert!(home.names_the_default_state_dir());

    let output = home.in_own_home(&["install", "--hosts", "claude-code", "--apply"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!home.names_the_default_state_dir());
    assert_eq!((home.files()[0].clone(), home.claude_json()), installed);
}

fn codex_patch(cwd: &Path) -> Value {
    json!({"session_id": SESSION, "turn_id": "turn", "cwd": cwd,
        "hook_event_name": "PreToolUse", "tool_name": "apply_patch", "tool_use_id": "c1",
        "tool_input": {"command": "*** Begin Patch\n*** Add File: x.txt\n+x\n*** End Patch"}})
}

#[test]
fn a_session_outside_a_repository_is_told_once_and_its_tool_calls_pass() {
    let home = Home::new();
    let plain = home.base.join("plain");
    fs::create_dir(&plain).unwrap();
    let sentence = "This folder is not in a Git repository, so LangSpan does not";
    for (host, tool) in [
        ("claude-code", edit(&plain, &plain.join("x.txt"), "toolu_1")),
        ("codex", codex_patch(&plain)),
    ] {
        let start = json!({"session_id": SESSION, "hook_event_name": "SessionStart",
            "cwd": plain, "source": "startup"});
        let prompt = json!({"session_id": SESSION, "hook_event_name": "UserPromptSubmit",
            "cwd": plain, "prompt": "go on"});
        for (event, told) in [(start, true), (prompt, false), (tool, false)] {
            let command = format!(
                "'{}' hook {host} --state-dir '{}'",
                env!("CARGO_BIN_EXE_langspan"),
                home.state_dir().display()
            );
            let (stdout, coverage) = home.run_hook(&command, &plain, &event);
            assert_eq!(coverage, "no_repository", "{host} {event}");
            assert_eq!(
                stdout.matches(sentence).count(),
                usize::from(told),
                "{stdout}"
            );
            assert_eq!(stdout.is_empty(), !told, "{stdout}");
        }
    }
}

#[test]
fn a_folder_where_git_fails_is_named_once_and_never_called_well() {
    let mut home = Home::new();
    home.start();
    let repo = home.repo("theirs");
    let settings = support::GIT_SETTINGS;
    let of_another = format!(
        "GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL='{settings}' GIT_TEST_ASSUME_DIFFERENT_OWNER=1"
    );
    let run = |host: &str, event: &Value| {
        let command = format!(
            "{of_another} '{}' hook {host} --state-dir '{}'",
            env!("CARGO_BIN_EXE_langspan"),
            home.state_dir().display()
        );
        home.run_hook(&command, &repo, event)
    };
    let told = |stdout: &str| {
        stdout.contains("does not coordinate your edits in this folder")
            && stdout.contains("dubious ownership")
            && stdout.contains("tell the person")
    };
    let mut turn = json!({"session_id": SESSION, "hook_event_name": "SessionStart",
        "cwd": repo, "source": "startup"});
    let write = edit(&repo, &repo.join("src/a.rs"), "toolu_1");
    let mut later = write.clone();
    later["session_id"] = "00000000-0000-4000-8000-0000000000ff".into();
    for (host, event, says) in [
        ("claude-code", &turn, true),
        ("claude-code", &write, false),
        ("claude-code", &later, true),
        ("claude-code", &later, false),
        ("codex", &codex_patch(&repo), true),
    ] {
        let (stdout, coverage) = run(host, event);
        assert_eq!(coverage, "git_failed", "{host} {event}");
        assert_eq!(told(&stdout), says, "{host} {event}: {stdout}");
        assert_eq!(stdout.is_empty(), !says, "{stdout}");
        assert!(!stdout.contains("permissionDecision"), "{stdout}");
    }
    turn = json!({"conversationId": SESSION, "workspacePaths": [repo], "invocationNum": 0});
    let (stdout, _) = run("antigravity --event PreInvocation", &turn);
    assert!(told(&stdout), "{stdout}");

    let mut doctor = home.command(&["doctor"]);
    let doctor = doctor
        .current_dir(&repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", settings)
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");
    let said = String::from_utf8(doctor.output().unwrap().stdout).unwrap();
    assert!(said.contains("because Git fails there"), "{said}");
}

#[test]
fn a_slow_git_is_told_as_slow_and_a_git_that_fails_later_still_as_failing() {
    let mut home = Home::new();
    home.start();
    let (repo, bin) = (home.repo("work"), home.base.join("bin"));
    fs::create_dir(&bin).unwrap();
    let (slow, broken) = (home.base.join("SLOW"), home.base.join("BROKEN"));
    let git = format!(
        "#!/bin/sh\n[ ! -e '{}' ] || exec sleep 60\n[ ! -e '{}' ] || {{ echo 'fatal: broken' >&2; exit 128; }}\nPATH=${{PATH#*:}}\nexec git \"$@\"\n",
        slow.display(),
        broken.display()
    );
    support::write_executable(bin.join("git"), &git);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |event: &Value| {
        let command = format!(
            "GIT_CEILING_DIRECTORIES=/ PATH='{path}' '{}' hook claude-code --state-dir '{}'",
            env!("CARGO_BIN_EXE_langspan"),
            home.state_dir().display()
        );
        home.run_hook(&command, &repo, event)
    };
    let step = |call: &str| run(&edit(&repo, &repo.join("src/a.rs"), call));

    fs::write(&slow, "").unwrap();
    let (told, coverage) = step("toolu_1");
    assert_eq!(coverage, "git_slow", "{told}");
    assert!(told.contains("because Git took too long"), "{told}");
    for wrong in [
        "fails",
        "tell the person",
        "git status",
        "permissionDecision",
    ] {
        assert!(!told.contains(wrong), "{wrong}: {told}");
    }
    assert_eq!(step("toolu_2"), (String::new(), "git_slow".into()));
    let mut doctor = home.command(&["doctor"]);
    let doctor = doctor
        .current_dir(&repo)
        .env("PATH", &path)
        .env("GIT_CEILING_DIRECTORIES", "/");
    let said = String::from_utf8(doctor.output().unwrap().stdout).unwrap();
    let line = said.lines().find(|line| line.contains("longer than 1 s"));
    let line = line.unwrap_or_else(|| panic!("{said}"));
    assert!(
        line.starts_with("note ") && line.contains("`langspan doctor` again"),
        "{line}"
    );
    assert!(!said.contains("git status"), "{said}");

    fs::remove_file(&slow).unwrap();
    assert_eq!(step("toolu_3").1, "admitted");
    fs::write(&broken, "").unwrap();
    let (told, coverage) = step("toolu_4");
    assert_eq!(coverage, "git_failed", "{told}");
    assert!(told.contains("because Git fails here"), "{told}");
}

#[test]
fn install_and_uninstall_work_from_a_deleted_folder() {
    let home = Home::new();
    home.claude_and_codex();
    let gone = home.base.join("gone");
    for (at, command) in ["install", "uninstall"].into_iter().enumerate() {
        fs::create_dir(&gone).unwrap();
        let words = [command, "--hosts", "claude-code,codex", "--apply"];
        let mut run = Process::new("/bin/sh");
        run.args(["-c", "rmdir \"$PWD\" && exec \"$0\" \"$@\""])
            .arg(env!("CARGO_BIN_EXE_langspan"))
            .args(words)
            .arg("--home")
            .arg(home.home())
            .arg("--state-dir")
            .arg(home.state_dir())
            .env("LANGSPAN_AUTOSTART", "off")
            .current_dir(&gone);
        let output = run.output().unwrap();
        assert!(output.status.success(), "{command}: {output:?}");
        let settings = home.home().join(".claude/settings.json");
        let ours = fs::read_to_string(settings).is_ok_and(|text| text.contains("hook claude-code"));
        assert_eq!(ours, at == 0, "{command}");
    }
}

#[test]
fn a_mere_warning_of_git_leaves_the_folder_coordinated() {
    let mut home = Home::new();
    home.start();
    let repo = home.repo("warned");
    let command = format!(
        "GIT_TRACE=1 '{}' hook claude-code --state-dir '{}'",
        env!("CARGO_BIN_EXE_langspan"),
        home.state_dir().display()
    );
    let write = edit(&repo, &repo.join("src/new.rs"), "toolu_1");
    let (_, coverage) = home.run_hook(&command, &repo, &write);
    assert_eq!(coverage, "admitted");
}

/// An earlier version wrote hooks into one project too; both would run.
#[test]
fn hooks_left_in_one_project_do_nothing_and_the_install_names_them() {
    let mut home = Home::new();
    home.claude_and_codex();
    let repo = home.repo("project");
    let left = |host: &str, event: &str| {
        format!(
            "'{}' hook {host}{event} --state-dir '{}' --workspace 'w' --root '{}' # langspan-managed:{host}:v1",
            env!("CARGO_BIN_EXE_langspan"),
            home.state_dir().display(),
            repo.display()
        )
    };
    let commands = [
        left("claude-code", ""),
        left("codex", ""),
        left("antigravity", " --event PreToolUse"),
    ];
    let files = [
        ".claude/settings.local.json",
        ".codex/hooks.json",
        ".agents/hooks.json",
    ];
    for (file, command) in files.iter().zip(&commands) {
        let path = repo.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let entry = json!([{"hooks": [{"type": "command", "command": command}]}]);
        fs::write(path, json!({"hooks": {"PreToolUse": entry}}).to_string()).unwrap();
    }
    home.start();
    let event = edit(&repo, &repo.join("src/a.rs"), "toolu_1").to_string();
    for (command, answer) in commands.iter().zip(["", "", r#"{"decision":"allow"}"#]) {
        let mut shell = Process::new("/bin/sh");
        shell.args(["-c", command]).env("LANGSPAN_AUTOSTART", "off");
        let ran = support::hook_output(&mut shell, &serde_json::from_str(&event).unwrap());
        assert!(ran.status.success(), "{ran:?}");
        assert_eq!(String::from_utf8(ran.stdout).unwrap(), answer);
    }
    let state = client::full_state(&home.state_dir()).unwrap();
    assert!(state.workspaces().is_empty() && state.sessions().is_empty());

    let said = install_said_in(&home, &repo.join("src"));
    for file in files {
        let path = repo.join(file).display().to_string();
        assert_eq!(said.matches(&path).count(), 1, "{path}: {said}");
    }
    assert!(
        said.contains("Delete the entries with `langspan-managed`"),
        "{said}"
    );
}

fn install_said_in(home: &Home, at: &Path) -> String {
    let said = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .current_dir(at)
        .args(["install", "--home"])
        .arg(home.home())
        .arg("--state-dir")
        .arg(home.state_dir())
        .output()
        .unwrap();
    String::from_utf8_lossy(&said.stdout).into_owned()
}

#[test]
fn a_projects_old_server_and_rule_are_named_only_where_langspan_wrote_them() {
    let home = Home::new();
    home.claude_and_codex();
    let repo = home.repo("project");
    let mcp = repo.join(".agents/mcp_config.json");
    let rule = repo.join(".agents/rules/langspan.md");
    fs::create_dir_all(rule.parent().unwrap()).unwrap();
    let server = |command: &str| {
        let state = home.state_dir();
        let args = ["mcp", "--state-dir", state.to_str().unwrap()];
        json!({"mcpServers": {"langspan": {"command": command, "args": args}}}).to_string()
    };
    fs::write(&mcp, server("/opt/someone/else")).unwrap();
    fs::write(&rule, "Ask before you use LangSpan.\n").unwrap();
    let said = install_said_in(&home, &repo);
    assert!(!said.contains(repo.to_str().unwrap()), "{said}");

    fs::write(&mcp, server(env!("CARGO_BIN_EXE_langspan"))).unwrap();
    fs::write(&rule, "<!-- langspan-managed:skill:v1 -->\nold\n").unwrap();
    let said = install_said_in(&home, &repo);
    let named = format!(
        "Delete the server `langspan` in {}, and the file {}.",
        mcp.display(),
        rule.display()
    );
    assert_eq!(said.matches(&named).count(), 1, "{named}: {said}");
}

#[test]
fn a_hook_adopts_the_id_a_person_registered_for_the_repository() {
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    home.start();
    let repo = home.repo("mixed");
    let project = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["workspace", "add", "covered"])
        .arg(&repo)
        .args(["--request-id", "ws-covered", "--state-dir"])
        .arg(home.state_dir())
        .output()
        .unwrap();
    assert!(project.status.success(), "{project:?}");
    let codex = home.installed_command(".codex/hooks.json", "SessionStart");
    let start = json!({
        "session_id": SESSION,
        "hook_event_name": "SessionStart",
        "cwd": repo,
        "source": "startup",
    });
    let (stdout, coverage) = home.run_hook(&codex, &repo, &start);
    assert_ne!(coverage, "unknown", "{stdout}");
    assert_ne!(coverage, "unsupported", "{stdout}");
    let Outcome::Status { state, .. } = client::call(&home.state_dir(), &status()).unwrap().outcome
    else {
        panic!("status expected");
    };
    assert!(
        !state.workspaces().contains_key(&user_workspace_id(&repo)),
        "no second ID"
    );
    let session = state
        .sessions()
        .values()
        .find(|session| session.session_id.starts_with("codex."))
        .expect("the Codex session is registered");
    assert_eq!(
        session.workspace_id, "covered",
        "it joined the existing workspace"
    );
}

/// A setup of another version wrote an option this version does not know.
#[test]
fn an_unknown_option_neither_ends_the_hook_nor_hides_the_entry_from_setup() {
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    home.start();
    let path = home.home().join(".claude/settings.json");
    let installed = fs::read_to_string(&path).unwrap();
    let other = installed.replace(
        " # langspan-managed:claude-code:user",
        " --from-another-version on # langspan-managed:claude-code:user",
    );
    assert_ne!(other, installed);
    fs::write(&path, &other).unwrap();

    let repo = home.repo("project");
    let (_, coverage) = home.run_hook(
        &home.installed_command(".claude/settings.json", "PreToolUse"),
        &repo,
        &edit(&repo.join("src"), &repo.join("src/a.rs"), "toolu_o1"),
    );
    assert_eq!(coverage, "admitted");
    let doctor = String::from_utf8(home.langspan(&["doctor"]).stdout).unwrap();
    assert!(
        doctor.contains("have --from-another-version, which this version does not write"),
        "{doctor}"
    );

    home.ok(&["install", "--apply"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), installed);
    fs::write(&path, &other).unwrap();
    home.ok(&["uninstall", "--apply"]);
    let after: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        after,
        serde_json::from_str::<Value>(CLAUDE_SETTINGS).unwrap()
    );
}

#[test]
fn an_mcp_entry_with_an_option_of_an_earlier_version_is_replaced() {
    let home = Home::new();
    home.claude_and_codex();
    let other = format!(
        "[mcp_servers.other]\ncommand = \"x\"\nargs = [\"mcp\", \"--state-dir\", {:?}]\n",
        home.state_dir()
    );
    home.write(".codex/config.toml", &other);
    home.ok(&["install", "--apply"]);
    let installed = home.files();
    let (json, toml) = (
        home.home().join(".claude.json"),
        home.home().join(".codex/config.toml"),
    );
    let codex = fs::read_to_string(&toml).unwrap();
    for old in [
        &["--accept-push", "on"][..],
        &[
            "--tools",
            "hooked",
            "--host",
            "claude-code",
            "--accept-push",
            "on",
        ],
        &["--tools", "hooked", "--host", "codex"],
    ] {
        let write = || {
            let mut claude = home.claude_json();
            let args = claude["mcpServers"]["langspan"]["args"]
                .as_array_mut()
                .unwrap();
            args.extend(old.iter().map(|arg| json!(arg)));
            fs::write(&json, serde_json::to_string_pretty(&claude).unwrap()).unwrap();
            let state = format!("{:?}", home.state_dir());
            let extended = format!("{state}, {}]", format!("{old:?}").trim_matches(['[', ']']));
            let (before, after) = codex.rsplit_once(&format!("{state}]")).unwrap();
            let text = format!("{before}{extended}{after}");
            fs::write(&toml, text).unwrap();
        };
        write();
        let doctor = String::from_utf8(home.langspan(&["doctor"]).stdout).unwrap();
        for path in [&json, &toml] {
            let says = format!(
                "{} has an option this version does not take",
                path.display()
            );
            assert!(doctor.contains(&says), "{doctor}");
        }
        let plan = String::from_utf8(home.langspan(&["setup"]).stdout).unwrap();
        for path in [&json, &toml] {
            let line = format!(
                "{} would be changed. It gets LangSpan's tools",
                path.display()
            );
            assert!(plan.contains(&line), "{plan}");
        }
        home.ok(&["install", "--apply"]);
        assert_eq!(home.files(), installed);
        write();
        home.ok(&["uninstall", "--apply"]);
        assert_eq!(home.claude_json()["mcpServers"]["langspan"], Value::Null);
        assert!(!fs::read_to_string(&toml).unwrap().contains("--tools"));
        home.ok(&["install", "--apply"]);
        assert_eq!(home.files(), installed);
    }
}

#[test]
fn a_user_install_registers_the_end_of_reply_events_and_doctor_names_any_left_out() {
    let home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    for (file, events) in [
        (
            ".claude/settings.json",
            &[
                "Stop",
                "StopFailure",
                "Interrupt",
                "SubagentStop",
                "PostToolBatch",
            ][..],
        ),
        (
            ".codex/hooks.json",
            &["Stop", "SubagentStart", "SubagentStop", "SessionEnd"][..],
        ),
    ] {
        for event in events {
            assert!(
                home.installed_command(file, event).contains("hook"),
                "{file} {event}"
            );
        }
    }
    let codex: Value =
        serde_json::from_str(&fs::read_to_string(home.home().join(".codex/hooks.json")).unwrap())
            .unwrap();
    assert_eq!(codex["hooks"]["Stop"][0]["hooks"][0]["command"], "say done");

    let path = home.home().join(".codex/hooks.json");
    let mut older = codex.clone();
    older["hooks"]["Stop"].as_array_mut().unwrap().truncate(1);
    older["hooks"].as_object_mut().unwrap().remove("SessionEnd");
    fs::write(&path, older.to_string()).unwrap();
    let before = fs::read(&path).unwrap();
    let text = String::from_utf8(home.langspan(&["doctor"]).stdout).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before, "doctor only reads");
    assert!(
        text.contains("FIX codex: ")
            && text.contains("hooks.json: not installed for Stop, SessionEnd")
            && text.contains("run `langspan install --hosts codex --apply` again"),
        "{text}"
    );
    home.ok(&["install", "--apply"]);
    let text = String::from_utf8(home.langspan(&["doctor"]).stdout).unwrap();
    assert!(!text.contains("hooks.json: not installed"), "{text}");
    home.ok(&["uninstall", "--apply"]);
    let after: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(after, serde_json::from_str::<Value>(CODEX_HOOKS).unwrap());
    let claude: Value = serde_json::from_str(
        &fs::read_to_string(home.home().join(".claude/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        claude,
        serde_json::from_str::<Value>(CLAUDE_SETTINGS).unwrap()
    );
}

/// A Homebrew-shaped prefix under the test's base: the binary in a versioned
/// keg, with the `opt` and `bin` links Homebrew makes pointing at it.
fn brew_keg(base: &Path, version: &str) -> PathBuf {
    let keg = base.join("brew/Cellar/langspan").join(version);
    fs::create_dir_all(keg.join("bin")).unwrap();
    support::link_program(
        Path::new(env!("CARGO_BIN_EXE_langspan")),
        &keg.join("bin/langspan"),
    );
    for (link, target) in [
        ("brew/opt/langspan", format!("../Cellar/langspan/{version}")),
        (
            "brew/bin/langspan",
            format!("../Cellar/langspan/{version}/bin/langspan"),
        ),
    ] {
        let link = base.join(link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    keg
}

#[test]
fn a_homebrew_install_names_the_stable_opt_path_and_survives_an_upgrade() {
    let home = Home::new();
    home.write(".claude/settings.json", CLAUDE_SETTINGS);
    home.write(".claude.json", CLAUDE_JSON);
    let repo = home.repo("project");
    let old = brew_keg(&home.base, "0.1.0");
    let brew = |args: &[&str]| -> String {
        let output = support::output_once_not_busy(|| {
            let mut command = Process::new(home.base.join("brew/bin/langspan"));
            command
                .args(args)
                .arg("--state-dir")
                .arg(home.state_dir())
                .env_remove("CLAUDE_PROJECT_DIR");
            command
        });
        String::from_utf8(output.stdout).unwrap()
    };
    let home_dir = home.home();
    let home_arg = home_dir.to_str().unwrap();
    let root = repo.to_str().unwrap();
    brew(&[
        "install",
        "--hosts",
        "claude-code",
        "--home",
        home_arg,
        "--apply",
    ]);
    let stable = home.base.join("brew/opt/langspan/bin/langspan");
    let quoted = format!("'{}'", stable.display());
    let claude: Value =
        serde_json::from_str(&fs::read_to_string(home_dir.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(
        claude["mcpServers"]["langspan"]["command"],
        json!(stable),
        "the MCP entry names the opt link, not the keg"
    );
    let user = home.installed_command(".claude/settings.json", "PreToolUse");
    assert!(user.starts_with(&quoted), "{user}");
    assert!(!user.contains("Cellar"), "{user}");

    brew_keg(&home.base, "0.2.0");
    fs::remove_dir_all(old).unwrap();
    let text = brew(&["doctor", "--home", home_arg, "--root", root]);
    assert!(text.contains("need attention"), "{text}");
    assert!(!text.contains("no longer exists"), "{text}");
    assert!(!text.contains("claude-code"), "{text}");
}

const OWNER_AGENTS: &str = "# My Codex notes\n\nPrefer small commits.\n";
const SKILL_HOSTS: &str = "claude-code,codex";

impl Home {
    fn skill_files(&self) -> Vec<(PathBuf, Option<String>)> {
        [
            ".claude/skills/langspan/SKILL.md",
            ".codex/AGENTS.md",
            ".claude/settings.json",
            ".claude.json",
            ".codex/hooks.json",
            ".codex/config.toml",
        ]
        .iter()
        .map(|relative| {
            let path = self.home().join(relative);
            (path.clone(), fs::read_to_string(&path).ok())
        })
        .collect()
    }
    fn doctor_lines(&self) -> String {
        String::from_utf8(self.langspan(&["doctor"]).stdout).unwrap()
    }
}

#[test]
fn install_writes_the_skill_doctor_reports_it_and_uninstall_removes_it_exactly() {
    use langspan::{cli::skill, install::Vendor};
    let home = Home::new();
    home.claude_and_codex();
    home.write(".codex/AGENTS.md", OWNER_AGENTS);
    let skill_md = home.home().join(".claude/skills/langspan/SKILL.md");

    let before = home.skill_files();

    let skill_path = |vendor, dir| skill::path(vendor, &home.home().join(dir));
    let claude = skill_path(Vendor::ClaudeCode, ".claude");
    let codex = skill_path(Vendor::Codex, ".codex");
    let dry = home.ok(&["install", "--hosts", SKILL_HOSTS]);
    assert!(
        dry.contains(&format!("{} would become (", claude.display())),
        "{dry}"
    );
    assert!(
        dry.contains(&format!(
            "{} would get the same skill text as {}.",
            codex.display(),
            claude.display()
        )),
        "{dry}"
    );
    assert_eq!(
        dry.matches(skill::SOURCE.lines().next().unwrap()).count(),
        1
    );
    assert!(dry.contains(skill::SOURCE.lines().next().unwrap()), "{dry}");
    assert!(dry.contains("Dry run; nothing was written"), "{dry}");
    assert_eq!(home.skill_files(), before);

    home.ok(&["install", "--hosts", SKILL_HOSTS, "--apply"]);
    assert_eq!(
        fs::read_to_string(&skill_md).unwrap(),
        skill::render(Vendor::ClaudeCode)
    );
    assert_eq!(
        fs::metadata(&skill_md).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let text = fs::read_to_string(home.home().join(".codex/AGENTS.md")).unwrap();
    assert!(text.starts_with(OWNER_AGENTS), "{text}");
    assert!(text.ends_with(&skill::render(Vendor::Codex)), "{text}");
    let text = home.doctor_lines();
    assert!(!text.contains("LangSpan skill"), "{text}");
    let again = home.ok(&["install", "--hosts", SKILL_HOSTS, "--apply"]);
    assert_eq!(
        again.matches("already matches").count(),
        11 + CODEX_PROFILE_FILES,
        "{again}"
    );

    let installed = fs::read_to_string(&skill_md).unwrap();
    fs::write(&skill_md, installed.replace("Never edit", "Do not edit")).unwrap();
    let text = home.doctor_lines();
    assert!(
        text.contains("FIX claude-code: the LangSpan skill in")
            && text.contains("differs from this version's"),
        "{text}"
    );
    home.ok(&["install", "--hosts", "claude-code", "--apply"]);
    assert_eq!(fs::read_to_string(&skill_md).unwrap(), installed);

    let dry = home.ok(&["uninstall", "--hosts", SKILL_HOSTS]);
    assert!(
        dry.contains(&format!("{} would be removed.", skill_md.display())),
        "{dry}"
    );
    home.ok(&["uninstall", "--hosts", SKILL_HOSTS, "--apply"]);
    assert!(!skill_md.exists());
    assert!(
        !skill_md.parent().unwrap().exists(),
        "its own folder goes too"
    );
    assert_eq!(
        fs::read_to_string(home.home().join(".codex/AGENTS.md")).unwrap(),
        OWNER_AGENTS
    );
    let nothing = home.ok(&["uninstall", "--hosts", SKILL_HOSTS, "--apply"]);
    assert!(!nothing.contains("SKILL.md"), "{nothing}");
}

/// Issue #87 part 2. The operating system's files and the real executable are
/// what is verified, so this runs the installer against a temporary home.
#[test]
fn the_task_skills_are_listed_written_owner_only_and_removed_without_touching_others() {
    use langspan::cli::task_skills::{self, SKILLS};
    let home = Home::new();
    home.claude_and_codex();
    let file = |name: &str| {
        home.home()
            .join(".claude/skills")
            .join(name)
            .join("SKILL.md")
    };

    assert!(SKILLS.iter().all(|skill| !file(skill.name).exists()));

    let dry = home.ok(&["install", "--hosts", "claude-code"]);
    for skill in &SKILLS {
        let text = task_skills::render(skill, &program());
        assert!(
            dry.contains(&format!(
                "{} would become ({} bytes).",
                file(skill.name).display(),
                text.len()
            )),
            "{dry}"
        );
        assert!(!file(skill.name).exists());
    }

    home.ok(&["install", "--hosts", "claude-code", "--apply"]);
    for skill in &SKILLS {
        assert_eq!(
            fs::read_to_string(file(skill.name)).unwrap(),
            task_skills::render(skill, &program())
        );
        assert_eq!(
            fs::metadata(file(skill.name)).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let theirs = home.write(".claude/skills/mine/SKILL.md", "my own skill\n");
    fs::write(
        file("langspan-land"),
        "<!-- langspan-managed:task-skill:v1 -->\nold\n",
    )
    .unwrap();
    home.ok(&["install", "--hosts", "claude-code", "--apply"]);
    assert_eq!(
        fs::read_to_string(file("langspan-land")).unwrap(),
        task_skills::render(&SKILLS[0], &program())
    );
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "my own skill\n");

    home.ok(&["uninstall", "--hosts", "claude-code", "--apply"]);
    assert!(SKILLS.iter().all(|skill| !file(skill.name).exists()));
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "my own skill\n");

    let foreign = home.write(
        ".claude/skills/langspan-recover/SKILL.md",
        "not langspan's\n",
    );
    let shown = home.ok(&["install", "--hosts", "claude-code", "--apply"]);
    let note = format!(
        "{} was not written by LangSpan, so it was left as it is",
        foreign.display()
    );
    assert!(shown.contains(&note), "{shown}");
    assert!(file("langspan-land").exists() && file("langspan").exists());
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "not langspan's\n");
    home.ok(&["uninstall", "--hosts", "claude-code", "--apply"]);
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "not langspan's\n");
}

#[test]
fn the_start_skill_is_written_once_for_claude_and_once_for_all_other_tools() {
    use langspan::cli::task_skills::{self, SKILLS};
    let home = Home::new();
    home.claude_and_codex();
    let start = (SKILLS.iter())
        .find(|skill| skill.name == "langspan-start")
        .expect("setup writes a start skill");
    let own = home.home().join(".claude/skills/langspan-start/SKILL.md");
    let shared = home.home().join(".agents/skills/langspan-start/SKILL.md");

    home.ok(&["install", "--hosts", "claude-code", "--apply"]);
    assert!(own.is_file() && !shared.exists());
    home.ok(&["install", "--hosts", SKILL_HOSTS, "--apply"]);
    for file in [&own, &shared] {
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            task_skills::render(start, &program())
        );
    }
    let skills = shared.parent().unwrap().parent().unwrap();
    assert_eq!(fs::read_dir(skills).unwrap().count(), 1);

    home.ok(&["uninstall", "--hosts", "claude-code", "--apply"]);
    assert!(!own.exists() && shared.is_file(), "Codex reads it");
    home.ok(&["uninstall", "--hosts", "codex", "--apply"]);
    assert!(!home.home().join(".agents").exists());
}

#[test]
fn the_start_skill_calls_the_program_that_wrote_it_whatever_is_first_on_path() {
    let home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--hosts", SKILL_HOSTS, "--apply"]);
    for folder in [".claude", ".agents"] {
        let file = home.home().join(folder);
        let text = fs::read_to_string(file.join("skills/langspan-start/SKILL.md")).unwrap();
        let check = format!("`'{}' status`", program().display());
        assert!(text.contains(&check), "{text}");
        assert!(!text.contains("`langspan "), "{text}");
    }
}

#[test]
fn claude_code_that_was_never_started_gets_its_tools_too() {
    let home = Home::new();
    home.write(".claude/settings.json", "{}\n");
    let file = home.home().join(".claude.json");
    let hosts = ["--hosts", "claude-code", "--apply"];
    home.ok(&[&["install"][..], &hosts].concat());
    let mut written: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(written.as_object().unwrap().len(), 1, "{written}");
    assert!(written["mcpServers"]["langspan"]["command"].is_string());
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    home.ok(&[&["uninstall"][..], &hosts].concat());
    assert!(!file.exists(), "nothing but the entry was in it");

    home.ok(&[&["install"][..], &hosts].concat());
    written["numStartups"] = 1.into();
    fs::write(&file, written.to_string()).unwrap();
    home.ok(&[&["uninstall"][..], &hosts].concat());
    let kept: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(kept, json!({"numStartups": 1}));
}

#[test]
fn one_skills_folder_for_all_tools_does_not_stop_the_uninstall() {
    let home = Home::new();
    home.claude_and_codex();
    fs::create_dir_all(home.home().join(".agents/skills")).unwrap();
    let link = home.home().join(".claude/skills");
    std::os::unix::fs::symlink("../.agents/skills", link).unwrap();
    home.ok(&["install", "--hosts", SKILL_HOSTS, "--apply"]);
    let shared = home.home().join(".agents/skills/langspan-start/SKILL.md");
    assert!(shared.is_file());

    home.ok(&["uninstall", "--apply"]);
    assert!(!shared.exists());
    let git = fs::read_to_string(home.home().join(".gitconfig")).unwrap_or_default();
    assert!(!git.contains("langspan"), "it went on to the end: {git}");
}

#[test]
fn an_uninstall_says_that_open_sessions_must_start_anew() {
    let home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    let told = "Start a new session in each coding tool that is open";
    let dry = home.ok(&["uninstall"]);
    assert!(!dry.contains(told), "{dry}");
    let removed = home.ok(&["uninstall", "--apply"]);
    assert!(
        removed.trim_end().lines().last().unwrap().contains(told),
        "{removed}"
    );
    let again = home.ok(&["uninstall", "--apply"]);
    assert!(!again.contains(told), "{again}");
}

#[test]
fn an_uninstall_dry_run_shows_each_section_file_with_its_own_remaining_text() {
    use langspan::cli::skill;
    let home = Home::new();
    home.claude_and_codex();
    let agents = home.write(".codex/AGENTS.md", OWNER_AGENTS);
    home.ok(&["install", "--hosts", "codex", "--apply"]);
    let hosts = ["--hosts", "codex"];

    let dry = home.ok(&[&["uninstall"][..], &hosts].concat());
    assert!(!dry.contains("would get the same skill text"), "{dry}");
    let shown = format!(
        "{} would become ({} bytes):\n{}",
        agents.display(),
        OWNER_AGENTS.len(),
        OWNER_AGENTS.trim_end()
    );
    assert!(dry.contains(&shown), "{dry}");
    let skill_line = skill::SOURCE.lines().next().unwrap();
    assert!(!dry.contains(skill_line), "{dry}");

    home.ok(&[&["uninstall", "--apply"][..], &hosts].concat());
    assert_eq!(fs::read_to_string(&agents).unwrap(), OWNER_AGENTS);
}

#[test]
fn a_skill_file_langspan_did_not_write_is_kept_and_the_rest_is_installed() {
    let home = Home::new();
    home.claude_and_codex();
    let mine = home.write(
        ".claude/skills/langspan/SKILL.md",
        "---\nname: langspan\n---\nMine.\n",
    );
    let codex = home.write(
        ".codex/AGENTS.md",
        "<!-- langspan-managed:skill:v1 end -->\n",
    );
    let shown = home.ok(&["install", "--apply"]);
    for (path, why) in [
        (&mine, "was not written by LangSpan"),
        (&codex, "holds a damaged LangSpan section or cannot be read"),
    ] {
        let note = format!("{} {why}, so it was left as it is", path.display());
        assert!(shown.contains(&note), "{shown}");
    }
    let text = home.doctor_lines();
    assert!(!text.contains("claude-code"), "{text}");
    assert!(text.contains(&codex.display().to_string()), "{text}");
    fs::remove_file(&codex).unwrap();
    let text = home.doctor_lines();
    assert!(!text.contains("skill"), "{text}");
    fs::write(&codex, "<!-- langspan-managed:skill:v1 end -->\n").unwrap();
    let removed = home.ok(&["uninstall", "--apply"]);
    let stays = format!("{} holds a damaged LangSpan section", codex.display());
    assert!(removed.contains(&stays), "{removed}");
    assert!(removed.contains("LangSpan's part in it stays"), "{removed}");
    fs::remove_file(&codex).unwrap();
    assert_eq!(
        fs::read_to_string(&mine).unwrap(),
        "---\nname: langspan\n---\nMine.\n"
    );
    for file in [
        ".claude/skills/langspan/SKILL.md",
        ".claude/skills/langspan-land/SKILL.md",
    ] {
        let path = home.home().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"\xff\xfe").unwrap();
        home.ok(&["install", "--apply"]);
        home.ok(&["uninstall", "--apply"]);
        assert_eq!(fs::read(&path).unwrap(), b"\xff\xfe");
    }
}

#[test]
fn a_program_under_another_name_is_entered_nowhere() {
    let home = Home::new();
    home.claude_and_codex();
    let program = home.base.join("langspan-copy");
    support::link_program(Path::new(env!("CARGO_BIN_EXE_langspan")), &program);
    let before = contents(&home.home());
    for args in [
        &["install", "--apply"][..],
        &["install", "--hosts", "codex", "--apply"],
        &["setup", "--yes"],
    ] {
        let known = home.command(args);
        let mut command = Process::new(&program);
        for (name, value) in known.get_envs() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let output = command.args(known.get_args()).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let line: Value = serde_json::from_slice(&output.stderr).unwrap();
        let said = line["message"].as_str().unwrap();
        assert!(said.contains("is not named `langspan`"), "{said}");
        assert_eq!(contents(&home.home()), before, "{args:?}");
    }
}

#[test]
fn keys_a_person_added_to_our_mcp_entries_stay_and_the_entries_stay_ours() {
    let home = Home::new();
    home.claude_and_codex();
    fs::create_dir_all(home.home().join(".gemini/antigravity")).unwrap();
    home.ok(&["install", "--apply"]);
    let files = [".claude.json", ".gemini/config/mcp_config.json"];
    for file in files {
        let read = || serde_json::from_str::<Value>(&home.read(file)).unwrap();
        let mut mine = read();
        let entry = &mut mine["mcpServers"]["langspan"];
        entry["disabled"] = json!(true);
        entry["env"] = json!({"K": "v"});
        let mut old = mine.clone();
        let args = &mut old["mcpServers"]["langspan"]["args"];
        args.as_array_mut()
            .unwrap()
            .extend([json!("--accept-push"), json!("on")]);
        home.write(file, &old.to_string());
        home.ok(&["install", "--apply"]);
        assert_eq!(read(), mine);
    }
    let doctor = home.doctor_lines();
    assert!(!doctor.contains("did not write"), "{doctor}");
    home.ok(&["uninstall", "--apply"]);
    for file in files {
        assert!(!home.read(file).contains("langspan"), "{file}");
    }
}

#[test]
fn prompts_kept_private_stay_so_until_the_person_shares_them() {
    let home = Home::new();
    home.claude_and_codex();
    let private = |file: &str| home.read(file).contains(" --prompt-summary off");
    let tools = [
        ".claude/settings.json",
        ".codex/hooks.json",
        ".grok/hooks/langspan.json",
    ];
    home.ok(&[
        "install",
        "--hosts",
        "claude-code",
        "--prompt-summary",
        "off",
        "--apply",
    ]);
    fs::create_dir_all(home.home().join(".grok")).unwrap();
    let shown = home.ok(&["install", "--apply"]);
    assert!(
        shown.contains("`langspan install --prompt-summary on` shares them"),
        "{shown}"
    );
    assert!(tools.iter().all(|file| private(file)), "{shown}");
    for again in [
        &["install", "--prompt-summary", "on", "--apply"][..],
        &["install", "--apply"],
    ] {
        home.ok(again);
        assert!(!tools.iter().any(|file| private(file)));
    }
}

#[test]
fn a_skills_folder_that_cannot_be_written_stops_nothing_else() {
    let home = Home::new();
    home.claude_and_codex();
    let skills = home.home().join(".claude/skills");
    std::os::unix::fs::symlink(home.base.join("gone"), &skills).unwrap();
    let shown = home.ok(&["install", "--apply"]);
    let line = shown
        .lines()
        .find(|line| line.starts_with("LangSpan's instructions for the agent are missing in"))
        .expect(&shown);
    for name in ["langspan", "langspan-land", "langspan-start"] {
        let path = skills.join(name).join("SKILL.md");
        assert!(line.contains(path.to_str().unwrap()), "{line}");
    }
    for file in [
        ".claude/settings.json",
        ".codex/AGENTS.md",
        ".agents/skills/langspan-start/SKILL.md",
    ] {
        assert!(home.read(file).contains("langspan-managed:"), "{file}");
    }
    assert!(home.read(".gitconfig").contains("langspan"));
}

#[test]
fn what_a_person_set_for_our_codex_server_survives_a_reinstall() {
    let home = Home::new();
    home.claude_and_codex();
    let install = ["install", "--hosts", "codex", "--apply"];
    home.ok(&install);
    let installed = home.read(".codex/config.toml");
    let end = "# langspan-managed:mcp:v1 end\n";
    let more = "enabled = false\nstartup_timeout_sec = 40\n\n[mcp_servers.langspan.tools.langspan_land]\napproval_mode = \"approve\"\n";
    let changed = installed.replace(end, &format!("{more}{end}"));
    let old = changed
        .lines()
        .map(|line| match line.strip_prefix("args = [\"mcp\"") {
            Some(rest) => format!(
                "args = [\"mcp\"{}, \"--accept-push\", \"on\"]\n",
                rest.trim_end_matches(']')
            ),
            None => format!("{line}\n"),
        })
        .collect::<String>();
    assert_ne!(old, changed);
    home.write(".codex/config.toml", &old);
    home.ok(&install);
    assert_eq!(home.read(".codex/config.toml"), changed);
    home.ok(&["uninstall", "--hosts", "codex", "--apply"]);
    assert_eq!(home.read(".codex/config.toml"), CODEX_CONFIG);
}

#[test]
fn guidance_files_that_are_symlinks_stop_neither_install_nor_uninstall_and_are_left_alone() {
    use langspan::{cli::skill, install::Vendor};
    let home = Home::new();
    home.claude_and_codex();
    let dotfiles = home.base.join("dotfiles");
    fs::create_dir_all(&dotfiles).unwrap();
    let target = dotfiles.join("AGENTS.md");
    fs::write(&target, OWNER_AGENTS).unwrap();
    let link = home.home().join(".codex/AGENTS.md");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let installed = home.ok(&["install", "--hosts", SKILL_HOSTS, "--apply"]);
    let note = format!("{} is a symlink, so it was left as it is", link.display());
    assert!(installed.contains(&note), "{installed}");
    home.record_codex_hook_review();
    let text = home.doctor_lines();
    assert!(!text.contains("FIX codex: "), "{text}");

    let section = skill::render(Vendor::Codex);
    fs::write(&target, &section).unwrap();
    let removed = home.ok(&["uninstall", "--hosts", SKILL_HOSTS, "--apply"]);
    let stays = format!("{note}; LangSpan's part in it stays until you remove it");
    assert!(removed.contains(&stays), "{removed}");
    assert_eq!(fs::read_to_string(&target).unwrap(), section);
    fs::write(&target, OWNER_AGENTS).unwrap();
    let removed = home.ok(&["uninstall", "--hosts", SKILL_HOSTS, "--apply"]);
    assert!(!removed.contains("AGENTS.md"), "{removed}");
    assert!(
        !home.home().join(".codex/hooks.json").exists()
            || !fs::read_to_string(home.home().join(".codex/hooks.json"))
                .unwrap()
                .contains("langspan"),
        "the hooks were removed"
    );
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&target).unwrap(), OWNER_AGENTS);
}

#[test]
fn codex_tables_appended_inside_the_block_are_recognized_and_kept_by_install() {
    let home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--hosts", "codex", "--apply"]);
    let path = home.home().join(".codex/config.toml");
    let installed = fs::read_to_string(&path).unwrap();
    let end = "# langspan-managed:mcp:v1 end\n";
    assert!(installed.ends_with(end), "{installed}");
    let appended = "\n[mcp_servers.notes]\ncommand = \"uvx\"\nargs = [\"notes\"]\n\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n";
    home.write(
        ".codex/config.toml",
        &installed.replace(end, &format!("{appended}{end}")),
    );

    let doctor = home.doctor_lines();
    assert!(!doctor.contains("no longer recognized"), "{doctor}");

    home.ok(&["install", "--hosts", "codex", "--apply"]);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!("{installed}{appended}")
    );
    home.ok(&["uninstall", "--hosts", "codex", "--apply"]);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!("{CODEX_CONFIG}\n{appended}")
    );
}

#[test]
fn doctor_warns_when_codex_would_not_read_the_whole_section() {
    use langspan::{cli::skill, install::Vendor};
    let home = Home::new();
    home.claude_and_codex();
    let long = format!("# Notes\n\n{}\n", "x".repeat(30 * 1024));
    home.write(".codex/AGENTS.md", &long);
    home.ok(&["install", "--hosts", "codex", "--apply"]);
    home.record_codex_hook_review();
    let text = home.doctor_lines();
    assert!(
        text.contains("FIX codex: ") && text.contains("32 KiB"),
        "{text}"
    );

    home.write(
        ".codex/AGENTS.md",
        &format!("{OWNER_AGENTS}\n{}", skill::render(Vendor::Codex)),
    );
    let text = home.doctor_lines();
    assert!(!text.contains("32 KiB"), "{text}");
    assert!(!text.contains("FIX codex"), "{text}");

    home.write(".codex/AGENTS.override.md", "# Override\n");
    let text = home.doctor_lines();
    assert!(
        text.contains("FIX codex: ") && text.contains("AGENTS.override.md"),
        "{text}"
    );
}

const HOSTS: [&str; 3] = ["claude-code", "codex", "antigravity"];

#[test]
fn uninstall_removes_the_files_install_created_in_an_empty_home_for_every_host() {
    for host in HOSTS {
        let home = Home::new();
        home.ok(&["install", "--hosts", host, "--apply"]);
        let installed = contents(&home.home());
        assert!(!installed.is_empty(), "{host}: install wrote nothing");

        let dry = home.ok(&["uninstall", "--hosts", host]);
        for path in installed.keys() {
            assert!(
                dry.contains(&format!("{} would be removed.", path.display())),
                "{host}: {dry}"
            );
        }
        assert_eq!(contents(&home.home()), installed, "{host}: dry run");

        let removed = home.ok(&["uninstall", "--hosts", host, "--apply"]);
        for path in installed.keys() {
            assert!(
                removed.contains(&format!("Removed {}.", path.display())),
                "{host}: {removed}"
            );
        }
        assert!(
            contents(&home.home()).is_empty(),
            "{host}: uninstall leaves no file that install created"
        );
        let again = home.ok(&["uninstall", "--hosts", host, "--apply"]);
        assert!(!again.contains("Removed"), "{host}: {again}");
        assert!(contents(&home.home()).is_empty(), "{host}");
    }
}

const OWN_MCP: &str = r#"{
  "mcpServers": {
    "docs": {
      "command": "npx",
      "args": [
        "docs"
      ]
    }
  }
}
"#;

/// An owner's hook definition in Antigravity's `hooks.json`.
const ANTIGRAVITY_HOOKS: &str = r#"{
  "format-on-save": {
    "PostToolUse": [
      {
        "matcher": "edit_file",
        "hooks": [
          {
            "type": "command",
            "command": "/x/format.sh",
            "timeout": 10
          }
        ]
      }
    ]
  }
}
"#;

#[test]
fn uninstall_keeps_files_that_held_the_owners_entries_byte_for_byte_for_every_host() {
    for host in HOSTS {
        let home = Home::new();
        match host {
            "claude-code" => {
                home.write(".claude/settings.json", CLAUDE_SETTINGS);
                home.write(".claude.json", CLAUDE_JSON);
            }
            "codex" => {
                home.write(".codex/hooks.json", CODEX_HOOKS);
                home.write(".codex/config.toml", CODEX_CONFIG);
                home.write(".codex/langspan.config.toml", "model = \"custom\"\n");
            }
            _ => {
                home.write(".gemini/config/hooks.json", ANTIGRAVITY_HOOKS);
                home.write(".gemini/config/mcp_config.json", OWN_MCP);
            }
        }
        home.write(".gitconfig", "[user]\n\tname = Me\n[alias]\n\tp = push\n");
        let before = contents(&home.home());
        home.ok(&["install", "--hosts", host, "--apply"]);
        let installed = contents(&home.home());
        assert_ne!(installed, before, "{host}: install changed nothing");
        home.ok(&["uninstall", "--hosts", host, "--apply"]);
        assert_eq!(
            contents(&home.home()),
            before,
            "{host}: only LangSpan's entries are removed"
        );
    }
}

#[test]
fn uninstall_removes_files_an_earlier_uninstall_left_empty_and_skips_absent_ones() {
    let cases: [(&str, &[(&str, &str)]); 2] = [
        (
            "codex",
            &[(".codex/hooks.json", "{}\n"), (".codex/config.toml", "")],
        ),
        (
            "antigravity",
            &[
                (".gemini/config/hooks.json", "{}\n"),
                (".gemini/config/mcp_config.json", "{}\n"),
            ],
        ),
    ];
    for (host, files) in cases {
        let home = Home::new();
        for (path, body) in files {
            home.write(path, body);
        }
        let before = contents(&home.home());
        let dry = home.ok(&["uninstall", "--hosts", host]);
        for (path, _) in files {
            let path = home.home().join(path);
            assert!(
                dry.contains(&format!("{} would be removed.", path.display())),
                "{host}: {dry}"
            );
        }
        assert_eq!(
            dry.matches("would be removed.").count(),
            files.len(),
            "{host}: {dry}"
        );
        assert!(!dry.contains("would become"), "{host}: {dry}");
        assert_eq!(contents(&home.home()), before, "{host}: dry run");

        let removed = home.ok(&["uninstall", "--hosts", host, "--apply"]);
        for (path, _) in files {
            let path = home.home().join(path);
            assert!(
                removed.contains(&format!("Removed {}.", path.display())),
                "{host}: {removed}"
            );
        }
        assert_eq!(
            removed.matches("Removed").count(),
            files.len(),
            "{host}: {removed}"
        );
        assert!(contents(&home.home()).is_empty(), "{host}");
    }
}

/// Every file under `dir` with its content, so a check can show that
/// nothing in a host's configuration changed.
fn contents(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    found
}

fn hosts_of(home: &Path, state_dir: &Path) -> Value {
    use langspan::install::user_install::detect::{UserHome, report};
    let home = UserHome::new(Some(home.to_path_buf())).unwrap();
    json!({"hosts": report(&home, state_dir)})
}

fn host<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|host| host["name"] == name)
        .unwrap_or_else(|| panic!("{name} missing from {report}"))
}

#[test]
fn hosts_reports_a_host_added_after_install_and_changes_nothing() {
    let home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--hosts", "claude-code", "--apply"]);
    home.write(".gemini/settings.json", "{}\n");
    home.write(".gemini/config/hooks.json", "{}\n");
    let before = contents(&home.home());

    let report: Value = home.hosts();
    assert_eq!(host(&report, "claude-code")["user_install"], "current");
    assert_eq!(host(&report, "claude-code")["next_step"], Value::Null);
    assert_eq!(host(&report, "codex")["present"], true);
    assert_eq!(host(&report, "codex")["user_install"], "none");
    assert!(
        report["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|each| each["name"] != "gemini-cli"),
        "{report}"
    );
    let antigravity = host(&report, "antigravity");
    assert_eq!(antigravity["present"], false, "{report}");
    assert_eq!(antigravity["user_install"], "none", "{report}");
    assert_eq!(
        antigravity["config_dir"],
        home.home()
            .join(".gemini/config")
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(antigravity["next_step"], Value::Null, "{report}");

    fs::create_dir(home.home().join(".gemini/antigravity")).unwrap();
    let report: Value = home.hosts();
    let added = host(&report, "antigravity");
    assert_eq!(added["present"], true, "{report}");
    assert_eq!(added["user_install"], "none", "{report}");
    let next = added["next_step"].as_str().unwrap();
    assert!(
        next.starts_with("langspan install --hosts antigravity --apply"),
        "{next}"
    );

    let other = hosts_of(&home.home(), &home.base.join("elsewhere"));
    assert_eq!(
        host(&other, "claude-code")["user_install"],
        "other_state_dir"
    );

    assert_eq!(contents(&home.home()), before, "detection writes nothing");
}

#[test]
fn hosts_recognizes_each_antigravity_data_directory_and_uses_it_in_the_plan() {
    let home = Home::new();
    home.write(".gemini/config/hooks.json", "{}\n");
    let doctor_sees_host = || {
        let output = home.langspan(&["doctor", "--json"]);
        let doctor: Value = serde_json::from_slice(&output.stdout).unwrap();
        doctor["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.starts_with("antigravity: not installed"))
            })
    };
    assert!(!doctor_sees_host());
    for flavor in ["antigravity", "antigravity-cli", "antigravity-ide"] {
        let marker = home.home().join(".gemini").join(flavor);
        fs::create_dir(&marker).unwrap();
        let report: Value = home.hosts();
        let agy = host(&report, "antigravity");
        assert_eq!(agy["present"], true, "{flavor}: {report}");
        assert!(doctor_sees_host(), "{flavor}");
        assert!(
            agy["next_step"]
                .as_str()
                .unwrap()
                .contains("--hosts antigravity")
        );
        let before = contents(&home.home());
        assert!(home.ok(&["install"]).contains("mcp_config.json"));
        assert_eq!(contents(&home.home()), before);
        fs::remove_dir(marker).unwrap();
    }
}

#[test]
fn hosts_uses_executables_without_running_them_and_scopes_home_and_path() {
    let home = Home::new();
    let bin = home.base.join("test-bin");
    fs::create_dir_all(&bin).unwrap();
    let marks = format!("#!/bin/sh\n: > '{}'\n", home.base.join("RAN").display());
    support::write_executable(bin.join("agy"), &marks);
    let path = std::env::var("PATH").unwrap();
    let git = format!("#!/bin/sh\nexport PATH='{path}'\nexec git \"$@\"\n");
    support::write_executable(bin.join("git"), &git);
    let present = |name| host(&home.hosts(), name)["present"].clone();
    let named = home.home().to_string_lossy().into_owned();
    let doctor = |path: &Path, option: &[&str]| {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let output = support::in_home(&mut command, &home.home())
            .current_dir(&home.base)
            .env("PATH", path)
            .args(["doctor", "--json"])
            .args(option)
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    // Codex has no global macOS application bundle, so only PATH is checked.
    support::write_executable(bin.join("codex"), &marks);
    let codex = "codex: not installed";
    assert!(doctor(&bin, &[]).contains(codex));
    assert!(!doctor(Path::new("test-bin"), &[]).contains(codex));
    let text = doctor(&bin, &["--home", &named]);
    assert!(text.contains(r#""problems":0"#), "{text}");
    assert!(!text.contains(": not installed"), "{text}");
    assert_eq!(present("antigravity"), false);
    let local = home.write(".local/bin/agy", &marks);
    assert_eq!(present("antigravity"), false);
    fs::set_permissions(&local, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(present("antigravity"), true);
    assert!(!home.base.join("RAN").exists());
}

#[test]
fn hosts_recognizes_managed_only_antigravity_and_leaves_a_foreign_coordinator_alone() {
    let home = Home::new();
    home.ok(&["install", "--hosts", "antigravity", "--apply"]);
    let report: Value = home.hosts();
    assert_eq!(host(&report, "antigravity")["user_install"], "current");
    fs::remove_file(home.home().join(".gemini/config/hooks.json")).unwrap();
    let other = home.base.join("other-state").to_string_lossy().into_owned();
    let plan = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .args(["install", "--apply", "--state-dir", &other, "--home"])
        .arg(home.home())
        .output()
        .unwrap();
    assert!(!plan.status.success());
    assert!(
        String::from_utf8_lossy(&plan.stderr).contains("different coordinator"),
        "{plan:?}"
    );
    assert!(!home.home().join(".gemini/config/hooks.json").exists());
}

#[test]
fn an_unreadable_host_directory_is_unknown_not_absent() {
    let home = Home::new();
    let locked = home.home().join("locked");
    fs::create_dir_all(locked.join(".codex")).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it anyway: nothing to show then.
    let unreadable = fs::metadata(locked.join(".codex")).is_err();
    let report = hosts_of(&locked, &home.state_dir());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    if !unreadable {
        return;
    }
    let codex = host(&report, "codex");
    assert_eq!(codex["present"], Value::Null, "{report}");
    assert_eq!(codex["user_install"], "unknown", "{report}");
    assert!(
        codex["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{report}"
    );
    assert_eq!(codex["next_step"], Value::Null, "{report}");
}

#[test]
fn the_daemon_notes_an_uninstalled_host_once_until_it_is_installed() {
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--hosts", "claude-code,codex", "--apply"]);
    fs::create_dir_all(home.home().join(".gemini/antigravity")).unwrap();
    home.write(".gemini/settings.json", "{}\n");
    home.write(".gemini/config/hooks.json", "{}\n");
    support::private_dir(&home.state_dir());
    let config = home.state_dir().join("config.json");
    fs::write(&config, r#"{"host_check_ms": 200}"#).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let before = contents(&home.home());

    let mut daemon = Process::new(env!("CARGO_BIN_EXE_langspan"));

    daemon.env("LANGSPAN_AUTOSTART", "off");
    support::in_home(&mut daemon, &home.home())
        .args(["daemon", "--state-dir"])
        .arg(support::socket_fits(home.state_dir()))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    home.daemon = Some(daemon.spawn().unwrap());
    let state_dir = home.state_dir();
    let held = |want: bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(response) = client::call(&state_dir, &status())
                && let Outcome::Status { state, .. } = response.outcome
                && state.uninstalled_hosts().contains_key("antigravity") == want
            {
                return state;
            }
            assert!(
                Instant::now() < deadline,
                "antigravity never held as {want}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let state = held(true);
    assert_eq!(
        state.uninstalled_hosts().keys().collect::<Vec<_>>(),
        ["antigravity"]
    );
    let events = |kind: &str| {
        let Outcome::Events { events } = client::call(
            &state_dir,
            &Request::new(
                "read",
                Command::Events {
                    after: 0,
                    limit: 1000,
                },
            ),
        )
        .unwrap()
        .outcome
        else {
            panic!("events expected");
        };
        events
            .iter()
            .filter(|event| serde_json::to_value(&event.event).unwrap()["type"] == kind)
            .count()
    };
    support::holds_for(
        "one host_not_installed record over several checks",
        Duration::from_millis(600),
        || events("host_not_installed") == 1,
    );

    let status_text = || {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["status", "--state-dir"])
            .arg(&state_dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let text = status_text();
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("hosts:")).collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(lines[0].contains("antigravity"), "{text}");
    assert!(
        lines[0].contains("langspan install --hosts antigravity"),
        "{text}"
    );

    let doctor = || String::from_utf8(home.langspan(&["doctor"]).stdout).unwrap();
    let report = doctor();
    assert!(
        report.contains("note antigravity: not installed"),
        "{report}"
    );
    let repo = home.repo("project");
    for (id, command) in [
        (
            "w1",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: repo.to_string_lossy().into(),
            },
        ),
        (
            "s1",
            Command::SessionRegister {
                session_id: "claude-code.s1".into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        ),
    ] {
        client::call(&state_dir, &Request::new(id, command)).unwrap();
    }
    let report = doctor();
    assert!(
        report.contains("FIX antigravity: not installed"),
        "{report}"
    );
    assert!(
        report.contains("langspan install --hosts antigravity"),
        "{report}"
    );
    assert_eq!(contents(&home.home()), before, "detection writes nothing");

    home.ok(&["install", "--hosts", "antigravity", "--apply"]);
    held(false);
    assert!(
        !status_text().lines().any(|l| l.starts_with("hosts:")),
        "the line is gone"
    );
    assert_eq!(events("host_cleared"), 1);
    assert_eq!(events("host_not_installed"), 1);
}

impl Home {
    /// A daemon in this home checking its hosts every 200 ms, logging to
    /// `daemon.log` in the base directory.
    fn start_host_check(&mut self) {
        support::private_dir(&self.state_dir());
        let config = self.state_dir().join("config.json");
        fs::write(&config, r#"{"host_check_ms": 200}"#).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        let log = fs::File::create(self.base.join("daemon.log")).unwrap();
        let mut daemon = Process::new(env!("CARGO_BIN_EXE_langspan"));
        daemon.env("LANGSPAN_AUTOSTART", "off");
        support::in_home(&mut daemon, &self.home())
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(self.state_dir()))
            .stdout(Stdio::null())
            .stderr(log);
        self.daemon = Some(daemon.spawn().unwrap());
    }
    /// Wait until `host` is held as not installed (or not); the state then.
    fn held(&self, host: &str, want: bool) -> langspan_core::State {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(response) = client::call(&self.state_dir(), &status())
                && let Outcome::Status { state, .. } = response.outcome
                && state.uninstalled_hosts().contains_key(host) == want
            {
                return state;
            }
            assert!(Instant::now() < deadline, "{host} never held as {want}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /// How many events of `kind` the coordinator has recorded.
    fn count(&self, kind: &str) -> usize {
        let Outcome::Events { events } = client::call(
            &self.state_dir(),
            &Request::new(
                "read",
                Command::Events {
                    after: 0,
                    limit: 1000,
                },
            ),
        )
        .unwrap()
        .outcome
        else {
            panic!("events expected");
        };
        events
            .iter()
            .filter(|event| serde_json::to_value(&event.event).unwrap()["type"] == kind)
            .count()
    }
}

#[test]
fn a_host_notice_is_kept_while_the_host_cannot_be_inspected() {
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--hosts", "claude-code,codex", "--apply"]);
    fs::create_dir_all(home.home().join(".gemini/antigravity")).unwrap();
    home.start_host_check();
    home.held("antigravity", true);

    let hooks = home.write(".gemini/config/hooks.json", "{ not json");
    let failures = || {
        fs::read_to_string(home.base.join("daemon.log"))
            .unwrap()
            .lines()
            .filter(|line| line.contains("host_check_failed"))
            .count()
    };
    support::wait_until(
        "the inspection error to be logged",
        Duration::from_secs(10),
        || failures() > 0,
    );
    support::holds_for(
        "the inspection error logged once and the host not cleared",
        Duration::from_millis(600),
        || failures() == 1 && home.count("host_cleared") == 0,
    );
    let state = home.held("antigravity", true);
    assert!(state.uninstalled_hosts().contains_key("antigravity"));
    assert_eq!(home.count("host_cleared"), 0);
    let log = fs::read_to_string(home.base.join("daemon.log")).unwrap();
    let failed: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("host_check_failed"))
        .collect();
    assert_eq!(failed.len(), 1, "logged once: {log}");
    assert!(
        failed[0].contains("antigravity") && failed[0].contains("hooks.json"),
        "{log}"
    );

    fs::remove_file(hooks).unwrap();
    support::holds_for(
        "the same notice kept, no new one and no clearing",
        Duration::from_millis(1000),
        || home.count("host_cleared") == 0 && home.count("host_not_installed") == 1,
    );
    home.held("antigravity", true);
    assert_eq!(home.count("host_cleared"), 0);
    assert_eq!(home.count("host_not_installed"), 1);
}

#[test]
fn following_the_status_advice_verbatim_installs_for_this_coordinator() {
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--hosts", "claude-code,codex", "--apply"]);
    fs::create_dir_all(home.home().join(".gemini/antigravity")).unwrap();
    home.start_host_check();
    home.held("antigravity", true);

    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["status", "--state-dir"])
        .arg(home.state_dir())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let line = text
        .lines()
        .find(|line| line.starts_with("hosts: detected antigravity"))
        .unwrap_or_else(|| panic!("{text}"));
    let advice = line.split('`').nth(1).unwrap_or_else(|| panic!("{line}"));

    let bin = Path::new(env!("CARGO_BIN_EXE_langspan")).parent().unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        support::path_without_agents().to_string_lossy()
    );
    for command in [advice.to_owned(), format!("{advice} --apply")] {
        let mut shell = Process::new("/bin/sh");
        let output = support::in_home(&mut shell, &home.home())
            .args(["-c", &command])
            .env("PATH", &path)
            .current_dir(&home.base)
            .output()
            .unwrap();
        assert!(output.status.success(), "{command}: {output:?}");
    }

    let report: Value = home.hosts();
    assert_eq!(
        host(&report, "antigravity")["user_install"],
        "current",
        "{advice}: {report}"
    );
    home.held("antigravity", false);
}

/// Issue #130: a user-level install whose state directory was named through
/// a symbolic link is the same coordinator as `doctor` run with its real
/// path; a genuinely different state directory still warns.
#[test]
fn doctor_takes_a_user_level_state_directory_named_through_a_link_for_the_same_one() {
    let home = Home::new();
    home.claude_and_codex();
    fs::create_dir(home.state_dir()).unwrap();
    let link = home.base.join("state-link");
    std::os::unix::fs::symlink(home.state_dir(), &link).unwrap();
    let other = home.base.join("other");
    fs::create_dir(&other).unwrap();
    let run = |state_dir: &Path, args: &[&str]| -> String {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .arg("--home")
            .arg(home.home())
            .arg("--state-dir")
            .arg(state_dir)
            .env_remove("CLAUDE_PROJECT_DIR")
            .output()
            .unwrap();
        assert!(output.status.success() || args[0] == "doctor", "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let warning = "different state directory";
    run(
        &link,
        &["install", "--hosts", "claude-code,codex", "--apply"],
    );
    let text = run(&home.state_dir(), &["doctor"]);
    assert!(!text.contains(warning), "{text}");
    let text = run(&other, &["doctor"]);
    assert!(
        text.contains("FIX claude-code: ") && text.contains(warning),
        "{text}"
    );
}

/// Issue #292: uninstall stops the coordinator, takes out the folders the
/// skill needed, and names what it leaves with the commands to remove it;
/// `--purge` removes the state directory too.
#[test]
fn uninstall_stops_the_coordinator_and_names_everything_it_leaves() {
    let mut home = Home::new();
    fs::create_dir(home.home().join(".claude")).unwrap();
    home.ok(&["install", "--hosts", "claude-code", "--apply"]);
    assert!(
        home.home()
            .join(".claude/skills/langspan/SKILL.md")
            .is_file()
    );
    home.start();

    let dry = home.ok(&["uninstall", "--purge"]);
    assert!(dry.contains("The coordinator would be stopped."), "{dry}");
    let state = home.state_dir();
    assert!(
        dry.contains(&format!("{} would be removed.", state.display())),
        "{dry}"
    );
    assert!(
        client::call(&state, &status()).is_ok(),
        "a dry run stops nothing"
    );

    let removed = home.ok(&["uninstall", "--apply"]);
    let mut daemon = home.daemon.take().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while daemon.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "the coordinator still runs: {removed}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(removed.contains("Stopped the coordinator."), "{removed}");
    assert!(
        contents(&home.home()).is_empty(),
        "{:?}",
        contents(&home.home())
    );
    assert!(!home.home().join(".claude/skills").exists());
    assert!(home.home().join(".claude").is_dir());
    let executable = fs::canonicalize(env!("CARGO_BIN_EXE_langspan")).unwrap();
    assert!(
        removed.contains(&format!("  rm '{}'", executable.display())),
        "{removed}"
    );
    assert!(
        removed.contains(&format!("  rm -r '{}'", state.display())),
        "{removed}"
    );
    assert!(state.is_dir());

    let purged = home.ok(&["uninstall", "--purge", "--apply"]);
    assert!(!state.exists(), "{purged}");
    assert!(
        purged.contains(&format!("Removed {}.", state.display())),
        "{purged}"
    );
    assert!(
        purged.contains(&format!("  rm '{}'", executable.display())),
        "{purged}"
    );
    assert!(!purged.contains("rm -r"), "{purged}");
}

#[test]
fn purge_removes_the_program_the_install_script_put_in_place() {
    let home = Home::new();
    fs::create_dir(home.home().join(".claude")).unwrap();
    fs::create_dir(home.home().join(".gemini")).unwrap();
    let bin = home.home().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let program = bin.join("langspan");
    support::link_program(Path::new(env!("CARGO_BIN_EXE_langspan")), &program);
    let run = |args: &[&str]| {
        let output = support::in_home(&mut Process::new(&program), &home.home())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let hosts = "claude-code,antigravity";
    run(&["install", "--hosts", hosts, "--apply"]);
    assert!(home.home().join(".gemini/config/rules").is_dir());
    let shown = format!("{} would be removed.", program.display());
    let dry = run(&["uninstall", "--purge"]);
    assert!(dry.contains(&shown) && program.is_file(), "{dry}");
    let kept = run(&["uninstall", "--apply"]);
    assert!(program.is_file(), "only --purge takes it: {kept}");

    let purged = run(&["uninstall", "--purge", "--apply"]);
    assert!(!program.exists(), "{purged}");
    assert!(!purged.contains("Left in place"), "{purged}");
    let gemini = fs::read_dir(home.home().join(".gemini")).unwrap();
    assert_eq!(gemini.count(), 0, "Antigravity would look in use");
    assert!(
        contents(&home.home()).is_empty(),
        "{:?}",
        contents(&home.home())
    );
}

/// `--purge` removes only a LangSpan state directory, and only on a whole
/// uninstall: other hosts' hooks still use it after `--hosts`.
#[test]
fn purge_refuses_a_folder_that_is_not_a_state_directory_and_a_partial_uninstall() {
    let home = Home::new();
    fs::create_dir(home.home().join(".claude")).unwrap();
    home.write("../state/notes.txt", "mine\n");
    let refused = home.langspan(&["uninstall", "--purge", "--apply"]);
    assert!(!refused.status.success(), "{refused:?}");
    let said = String::from_utf8(refused.stderr).unwrap();
    assert!(said.contains("not a LangSpan state directory"), "{said}");
    assert!(home.state_dir().join("notes.txt").is_file());

    let partial = home.langspan(&["uninstall", "--hosts", "claude-code", "--purge"]);
    assert!(!partial.status.success(), "{partial:?}");
    let said = String::from_utf8(partial.stderr).unwrap();
    assert!(said.contains("--purge"), "{said}");
}

/// Uninstall signals the process id the coordinator reports only while a
/// coordinator holds `daemon.lock`: without it the id may name another
/// process, which is left running.
#[test]
fn uninstall_signals_no_process_when_no_coordinator_holds_the_lock() {
    use std::io::{BufRead, BufReader};
    let home = Home::new();
    fs::create_dir(home.home().join(".claude")).unwrap();
    let state = home.state_dir();
    support::private_dir(&state);
    let socket = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let mut bystander = Process::new("sleep").arg("30").spawn().unwrap();
    let pid = bystander.id();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let asked: Value = serde_json::from_str(&line).unwrap();
            let answer = langspan::protocol::Response {
                version: u16::try_from(asked["version"].as_u64().unwrap()).unwrap(),
                request_id: asked["request_id"].as_str().unwrap().into(),
                replayed: false,
                generation: 0,
                lease_valid: None,
                outcome: Outcome::Version {
                    version: "0".into(),
                    pid,
                },
            };
            let _ = writeln!(stream, "{}", serde_json::to_string(&answer).unwrap());
        }
    });
    let said = home.ok(&["uninstall", "--apply"]);
    let alive = bystander.try_wait().unwrap().is_none();
    let _ = bystander.kill();
    let _ = bystander.wait();
    assert!(alive, "{said}");
    assert!(!said.contains("Stopped the coordinator."), "{said}");
}

/// A state directory holding `daemon.lock`, which the returned file locks,
/// as a coordinator does from before it binds its socket.
fn held_lock(home: &Home) -> (PathBuf, fs::File) {
    fs::create_dir(home.home().join(".claude")).unwrap();
    let state = home.state_dir();
    support::private_dir(&state);
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(state.join("daemon.lock"))
        .unwrap();
    lock.set_permissions(fs::Permissions::from_mode(0o600))
        .unwrap();
    lock.try_lock().unwrap();
    (state, lock)
}

/// Review of #418: a coordinator that is starting holds `daemon.lock` before
/// it binds its socket. Uninstall treats a held lock as a running coordinator
/// whether or not it answers: one that never answers fails the uninstall with
/// the state directory kept, and a dry run says it would be stopped.
#[test]
fn uninstall_refuses_to_purge_while_a_silent_coordinator_holds_the_lock() {
    let home = Home::new();
    let (state, _lock) = held_lock(&home);
    let dry = home.ok(&["uninstall", "--purge"]);
    assert!(dry.contains("The coordinator would be stopped."), "{dry}");

    let mut uninstall = home.command(&["uninstall", "--purge", "--apply"]);
    let refused = uninstall.env("LANGSPAN_TEST_CALL_MS", "100").output();
    let refused = refused.unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    let said = String::from_utf8(refused.stderr).unwrap();
    assert!(said.contains("holds daemon.lock"), "{said}");
    assert!(state.join("daemon.lock").is_file(), "{said}");
}

/// A coordinator that frees `daemon.lock` while uninstall waits for it to
/// answer has stopped: the purge goes ahead and signals no process.
#[test]
fn uninstall_purges_once_a_silent_coordinator_frees_the_lock() {
    let home = Home::new();
    let (state, lock) = held_lock(&home);
    // Uninstall leaves no sign that it is waiting, so the lock is freed 1 s
    // after it starts, later than one call may take. Freed before it looks,
    // it waits for nothing, and the same assertions hold.
    let started = Instant::now();
    let release = std::thread::spawn(move || {
        support::wait_until("1 s into the uninstall", Duration::from_secs(10), || {
            started.elapsed() >= Duration::from_secs(1)
        });
        drop(lock);
    });
    let mut uninstall = home.command(&["uninstall", "--purge", "--apply"]);
    let purged = uninstall.env("LANGSPAN_TEST_CALL_MS", "400").output();
    let purged = purged.unwrap();
    release.join().unwrap();
    assert!(purged.status.success(), "{purged:?}");
    let purged = String::from_utf8(purged.stdout).unwrap();
    assert!(!state.exists(), "{purged}");
    assert!(!purged.contains("Stopped the coordinator."), "{purged}");
}

#[test]
fn uninstall_purges_when_the_coordinator_ends_instead_of_answering() {
    use std::io::{BufRead, BufReader};
    let home = Home::new();
    let (state, lock) = held_lock(&home);
    let socket = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let ending = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) > 0 {
                break;
            }
        }
        drop(lock);
    });
    let purged = home.ok(&["uninstall", "--purge", "--apply"]);
    ending.join().unwrap();
    assert!(!state.exists(), "{purged}");
}

/// A state directory without `daemon.lock`, or none at all, has no
/// coordinator to stop.
#[test]
fn uninstall_stops_nothing_without_a_state_directory_or_its_lock() {
    let home = Home::new();
    fs::create_dir(home.home().join(".claude")).unwrap();
    let said = home.ok(&["uninstall", "--apply"]);
    assert!(!said.contains("coordinator"), "{said}");
    let state = home.state_dir();
    support::private_dir(&state);
    let said = home.ok(&["uninstall", "--purge", "--apply"]);
    assert!(!said.contains("coordinator"), "{said}");
    assert!(!state.exists(), "{said}");
}

fn read_event(session: &str, cwd: &Path, file: &Path, tool_use_id: &str) -> Value {
    json!({
        "session_id": session,
        "transcript_path": "/dev/null",
        "cwd": cwd,
        "permission_mode": "default",
        "hook_event_name": "PostToolUse",
        "tool_name": "Read",
        "tool_input": {"file_path": file},
        "tool_response": {"file": {"filePath": file}},
        "tool_use_id": tool_use_id,
    })
}

#[test]
fn a_session_reaching_a_second_repository_is_briefed_there_once_as_its_own_session() {
    const BOB: &str = "00000000-0000-4000-8000-0000000000b2";
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    home.start();
    let pre = home.installed_command(".claude/settings.json", "PreToolUse");
    let post = home.installed_command(".claude/settings.json", "PostToolUse");
    let a = home.repo("service-a");
    let b = home.repo("service-b");

    let (_, coverage) = home.run_hook(
        &post,
        &a,
        &read_event(SESSION, &a, &a.join("src/a.rs"), "r0"),
    );
    assert_eq!(coverage, "read_recorded");
    let mut bob = edit(&b, &b.join("src/a.rs"), "bob1");
    bob["session_id"] = json!(BOB);
    assert_eq!(home.run_hook(&pre, &b, &bob).1, "admitted");

    let (stdout, _) = home.run_hook(
        &post,
        &a,
        &read_event(SESSION, &a, &b.join("src/a.rs"), "r1"),
    );
    let context =
        serde_json::from_str::<Value>(&stdout).unwrap()["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_owned();
    assert!(
        context.contains("First work in service-b in this session."),
        "{context}"
    );
    assert!(context.contains("src/a.rs"), "{context}");
    let (stdout, _) = home.run_hook(
        &post,
        &a,
        &read_event(SESSION, &a, &b.join("src/a.rs"), "r2"),
    );
    assert_eq!(stdout, "");

    let plain = format!("claude-code.{SESSION}");
    let derived = {
        let Outcome::Status { state, .. } =
            client::call(&home.state_dir(), &status()).unwrap().outcome
        else {
            panic!("status expected");
        };
        let found: Vec<_> = state
            .sessions()
            .keys()
            .filter(|id| id.as_str().starts_with(&format!("{plain}.w")))
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].as_str().to_owned()
    };
    let Outcome::Status { state, .. } = client::call(&home.state_dir(), &status()).unwrap().outcome
    else {
        panic!("status expected");
    };
    let plain = format!("claude-code.{SESSION}");
    assert_eq!(
        state.sessions()[plain.as_str()].workspace_id,
        user_workspace_id(&a)
    );
    let second = &state.sessions()[derived.as_str()];
    assert_eq!(second.workspace_id, user_workspace_id(&b));
    assert_eq!(second.parent.as_deref(), Some(plain.as_str()));

    let (_, coverage) = home.run_hook(&pre, &a, &edit(&a, &b.join("src/a.rs"), "e1"));
    assert_ne!(coverage, "unsupported");
    assert_ne!(coverage, "admitted", "Bob's edit in B holds the file");

    let end = home.installed_command(".claude/settings.json", "SessionEnd");
    let ended = json!({"session_id": SESSION, "cwd": a, "hook_event_name": "SessionEnd",
        "transcript_path": "/dev/null", "reason": "other"});
    assert_eq!(home.run_hook(&end, &a, &ended).1, "session_ended");
    let Outcome::Status { state, .. } = client::call(&home.state_dir(), &status()).unwrap().outcome
    else {
        panic!("status expected");
    };
    for id in [plain.as_str(), derived.as_str()] {
        assert!(
            state
                .activity()
                .get(id)
                .is_some_and(|activity| activity.ended),
            "{id} still live"
        );
    }
}

#[test]
fn a_codex_patch_into_a_second_repository_is_its_own_session_there() {
    const CODEX: &str = "22222222-2222-4222-8222-222222222222";
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    home.start();
    let pre = home.installed_command(".codex/hooks.json", "PreToolUse");
    let a = home.repo("service-a");
    let b = home.repo("service-b");
    let patch = |file: &Path| {
        format!(
            "*** Begin Patch\n*** Update File: {}\n@@\n-fn a() {{}}\n+fn a() {{ }}\n*** End Patch",
            file.display()
        )
    };
    let event = |cwd: &Path, file: &Path, id: &str| {
        json!({
            "session_id": CODEX,
            "cwd": cwd,
            "hook_event_name": "PreToolUse",
            "tool_name": "apply_patch",
            "tool_use_id": id,
            "tool_input": {"command": patch(file)},
        })
    };
    let (_, coverage) = home.run_hook(&pre, &a, &event(&a, &a.join("src/a.rs"), "p0"));
    assert_eq!(coverage, "admitted");
    let (_, coverage) = home.run_hook(&pre, &a, &event(&a, &b.join("src/a.rs"), "p1"));
    assert_eq!(coverage, "admitted");

    let Outcome::Status { state, .. } = client::call(&home.state_dir(), &status()).unwrap().outcome
    else {
        panic!("status expected");
    };
    let plain = format!("codex.{CODEX}");
    let second: Vec<_> = state
        .sessions()
        .iter()
        .filter(|(id, _)| id.as_str().starts_with(&format!("{plain}.w")))
        .collect();
    assert_eq!(second.len(), 1, "{:?}", state.sessions().keys());
    assert_eq!(second[0].1.workspace_id, user_workspace_id(&b));
    assert_eq!(second[0].1.parent.as_deref(), Some(plain.as_str()));
}

#[test]
fn a_subagent_stop_ends_the_subagents_sessions_in_every_repository_it_worked_in() {
    const AGENT: &str = "a8830b110c1d1bfdf";
    let mut home = Home::new();
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    home.start();
    let pre = home.installed_command(".claude/settings.json", "PreToolUse");
    let a = home.repo("service-a");
    let b = home.repo("service-b");
    let by_agent = |mut event: Value| {
        event["agent_id"] = json!(AGENT);
        event
    };
    assert_eq!(
        home.run_hook(&pre, &a, &edit(&a, &a.join("src/a.rs"), "p1"))
            .1,
        "admitted"
    );
    assert_eq!(
        home.run_hook(&pre, &a, &by_agent(edit(&a, &a.join("src/b.rs"), "s1")))
            .1,
        "admitted"
    );
    assert_eq!(
        home.run_hook(&pre, &a, &by_agent(edit(&a, &b.join("src/a.rs"), "s2")))
            .1,
        "admitted"
    );
    let lead = format!("claude-code.{SESSION}");
    let plain = format!("{lead}.{AGENT}");
    let sessions = |home: &Home| {
        let Outcome::Status { state, .. } =
            client::call(&home.state_dir(), &status()).unwrap().outcome
        else {
            panic!("status expected");
        };
        state
    };
    let state = sessions(&home);
    let derived: Vec<String> = state
        .sessions()
        .keys()
        .filter(|id| id.as_str().starts_with(&format!("{plain}.w")))
        .map(|id| id.as_str().to_owned())
        .collect();
    assert_eq!(derived.len(), 1, "{derived:?}");
    assert_eq!(
        state.sessions()[derived[0].as_str()].workspace_id,
        user_workspace_id(&b)
    );

    let stop = home.installed_command(".claude/settings.json", "SubagentStop");
    let stopped = json!({"session_id": SESSION, "agent_id": AGENT, "cwd": a,
        "hook_event_name": "SubagentStop", "stop_hook_active": false,
        "transcript_path": "/dev/null", "agent_transcript_path": "/dev/null"});
    assert_eq!(home.run_hook(&stop, &a, &stopped).1, "subagent_ended");

    let state = sessions(&home);
    let ended = |id: &str| {
        state
            .activity()
            .get(id)
            .is_some_and(|activity| activity.ended)
    };
    for id in [plain.as_str(), derived[0].as_str()] {
        assert!(
            ended(id),
            "issue #1451: {id} is still live after its SubagentStop"
        );
    }
    assert!(!ended(&lead), "the lead is still working");
}

fn worker_in_two_repositories(home: &mut Home, agent: &str) -> (PathBuf, String, String) {
    home.claude_and_codex();
    home.ok(&["install", "--apply"]);
    home.start();
    let pre = home.installed_command(".claude/settings.json", "PreToolUse");
    let a = home.repo("service-a");
    let b = home.repo("service-b");
    let by_agent = |mut event: Value| {
        event["agent_id"] = json!(agent);
        event
    };
    for (file, id) in [(a.join("src/b.rs"), "s1"), (b.join("src/a.rs"), "s2")] {
        assert_eq!(
            home.run_hook(&pre, &a, &by_agent(edit(&a, &file, id))).1,
            "admitted"
        );
    }
    let plain = format!("claude-code.{SESSION}.{agent}");
    let derived = subagent_sessions(home, &plain)
        .into_iter()
        .find(|id| id != &plain)
        .expect("a session derived for service-b");
    (a, plain, derived)
}

fn subagent_sessions(home: &Home, plain: &str) -> Vec<String> {
    let Outcome::Status { state, .. } = client::call(&home.state_dir(), &status()).unwrap().outcome
    else {
        panic!("status expected");
    };
    state
        .sessions()
        .keys()
        .map(|id| id.as_str().to_owned())
        .filter(|id| id == plain || id.starts_with(&format!("{plain}.w")))
        .collect()
}

fn live_subagent_sessions(home: &Home, plain: &str) -> Vec<String> {
    let Outcome::Status { state, .. } = client::call(&home.state_dir(), &status()).unwrap().outcome
    else {
        panic!("status expected");
    };
    subagent_sessions(home, plain)
        .into_iter()
        .filter(|id| !state.activity().get(id.as_str()).is_some_and(|a| a.ended))
        .collect()
}

fn subagent_stop(agent: &str, cwd: &Path) -> Value {
    json!({"session_id": SESSION, "agent_id": agent, "cwd": cwd,
        "hook_event_name": "SubagentStop", "stop_hook_active": false,
        "transcript_path": "/dev/null", "agent_transcript_path": "/dev/null"})
}

#[test]
fn a_subagent_stop_from_outside_any_repository_ends_its_sessions_in_every_repository() {
    const AGENT: &str = "ab2ba6866f70b4301";
    let mut home = Home::new();
    let (_, plain, _) = worker_in_two_repositories(&mut home, AGENT);
    assert_eq!(live_subagent_sessions(&home, &plain).len(), 2);
    let scratch = home.home();
    let stop = home.installed_command(".claude/settings.json", "SubagentStop");
    assert_eq!(
        home.run_hook(&stop, &scratch, &subagent_stop(AGENT, &scratch))
            .1,
        "subagent_ended"
    );
    assert_eq!(
        live_subagent_sessions(&home, &plain),
        Vec::<String>::new(),
        "issue #1465: a worker whose last turn ended outside a repository stays live"
    );
}

#[test]
fn a_subagent_stop_that_runs_out_of_time_is_ended_by_the_next_hook_run() {
    const AGENT: &str = "ae030de32d44f1ae5";
    let mut home = Home::new();
    let (a, plain, _) = worker_in_two_repositories(&mut home, AGENT);
    let stop = home.installed_command(".claude/settings.json", "SubagentStop");
    let (body, comment) = stop
        .split_once(" #")
        .expect("an installed command with its marker");
    let hurried = format!("{body} --budget-ms 1 #{comment}");
    let owed = home.state_dir().join("subagent-stops").join(&plain);
    support::wait_until(
        "a stop that read its event before its time was over",
        std::time::Duration::from_secs(20),
        || {
            let said = home.run_hook(&hurried, &a, &subagent_stop(AGENT, &a)).1;
            assert_ne!(said, "subagent_ended");
            owed.exists()
        },
    );
    assert_eq!(live_subagent_sessions(&home, &plain).len(), 2);
    let pre = home.installed_command(".claude/settings.json", "PreToolUse");
    let (body, comment) = pre.split_once(" #").unwrap();
    let pre = format!("{body} --budget-ms 4000 #{comment}");
    assert_eq!(
        home.run_hook(&pre, &a, &edit(&a, &a.join("src/a.rs"), "lead-1"))
            .1,
        "admitted"
    );
    assert_eq!(
        live_subagent_sessions(&home, &plain),
        Vec::<String>::new(),
        "issue #1465: a SubagentStop that ran out of time left its worker live; still owed: {}",
        owed.exists()
    );
}
