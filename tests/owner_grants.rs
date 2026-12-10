#![cfg(unix)]
//! Owner-grant commands need the owner's own action (issue #335, ADR 0039).
//! A plain client writes each command's golden request frame to a real
//! coordinator's socket. This starts a daemon because what is verified is the
//! socket path and the coordinator reading the owner's `config.json` again
//! for each request. The commands come from the vectors every wire command
//! has (`tests/command_vectors.rs`) and the class table, so a new owner grant
//! is tried here through its vector, and fails the list below until ADR
//! 0039's table and the usage page name it.

#[path = "support/golden.rs"]
mod golden;
mod support;

use langspan::protocol::Request;
use langspan_core::{Authority, authority};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// A coordinator of the test's own, on a state directory of its own.
struct Coordinator {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Coordinator {
    fn start(_name: &str) -> Self {
        let base = support::scratch_dir("lsog");
        fs::create_dir_all(base.join("state")).unwrap();
        fs::set_permissions(base.join("state"), fs::Permissions::from_mode(0o700)).unwrap();
        let daemon = support::Owned::spawn(
            Command::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(base.join("state")))
                .stdout(Stdio::null())
                .stderr(fs::File::create(base.join("daemon.log")).unwrap()),
        );
        support::daemon_ready(&base.join("state"));
        Self {
            base,
            _daemon: daemon,
        }
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    /// Writes `frame` to a new connection, as any client of the socket can,
    /// and reads the reply.
    fn send(&self, frame: &[u8]) -> Value {
        let mut stream = UnixStream::connect(self.state().join("daemon.sock")).unwrap();
        stream.write_all(frame).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error}: {line}"))
    }
}

impl Drop for Coordinator {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// Every command vector whose command is an owner grant: its op and frame.
fn owner_grant_vectors() -> Vec<(String, Vec<u8>)> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut vectors: Vec<(String, Vec<u8>)> = fs::read_dir(&fixtures)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().ends_with("-command-v10.json"))
        .filter_map(|path| {
            let frame = fs::read(&path).unwrap();
            let request: Request = serde_json::from_slice(&frame)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let op = serde_json::to_value(&request.command).unwrap()["op"]
                .as_str()
                .unwrap()
                .to_owned();
            (authority(&request.command) == Authority::OwnerGrant).then_some((op, frame))
        })
        .collect();
    vectors.sort();
    vectors
}

#[track_caller]
fn assert_refused(reply: &Value, op: &str, config: &Path) {
    let outcome = &reply["outcome"];
    assert_eq!(outcome["type"], "error", "{op}: {reply}");
    assert_eq!(outcome["code"], "owner_grant_off", "{op}: {reply}");
    let message = outcome["message"].as_str().unwrap();
    assert!(
        message.contains(config.to_str().unwrap()),
        "{op}: {message}"
    );
    let how = if config.exists() {
        format!("set \"owner_grants\": true in {}", config.display())
    } else {
        r#"{"owner_grants": true}"#.into()
    };
    assert!(message.contains(&how), "{op}: {message}");
    assert!(message.contains("run the command again"), "{op}: {message}");
}

#[test]
fn each_owner_grant_is_refused_until_the_owner_allows_it_and_again_once_off() {
    let vectors = owner_grant_vectors();
    let ops: Vec<&str> = vectors.iter().map(|(op, _)| op.as_str()).collect();
    assert_eq!(
        ops,
        [
            "auto_check_enable",
            "compact",
            "graph_export",
            "graph_import",
            "observe_wake",
            "remote_enable",
            "set_policy",
            "wake_enable",
            "workspace_remove",
        ],
        "ADR 0039's table and docs/usage name every owner grant"
    );
    let c = Coordinator::start("each");
    let config = c.state().join("config.json");

    for (op, frame) in &vectors {
        assert_refused(&c.send(frame), op, &config);
    }
    let log = fs::read_to_string(c.base.join("daemon.log")).unwrap();
    let refused: Vec<Value> = log
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["event"] == "owner_grant_refused")
        .collect();
    assert_eq!(refused.len(), vectors.len(), "{log}");
    assert!(
        refused.iter().any(|line| line["request_id"] == "compact-1"),
        "{log}"
    );
    let status =
        c.send(b"{\"version\":10,\"request_id\":\"read\",\"command\":{\"op\":\"status\"}}\n");
    assert_eq!(status["outcome"]["type"], "status", "{status}");

    support::owner_grants(&c.state(), true);
    for (op, frame) in &vectors {
        let reply = c.send(frame);
        assert_ne!(reply["outcome"]["code"], "owner_grant_off", "{op}: {reply}");
        assert_eq!(reply["replayed"], false, "{op}: {reply}");
    }

    support::owner_grants(&c.state(), false);
    for (op, frame) in &vectors {
        assert_refused(&c.send(frame), op, &config);
    }
}

#[test]
fn a_config_json_that_cannot_be_read_refuses_and_says_why() {
    let c = Coordinator::start("bad");
    let config = c.state().join("config.json");
    fs::write(&config, r#"{"owner_grants":"yes"}"#).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    for (op, frame) in owner_grant_vectors() {
        let reply = c.send(&frame);
        assert_eq!(reply["outcome"]["code"], "owner_grant_off", "{op}: {reply}");
        let message = reply["outcome"]["message"].as_str().unwrap();
        assert!(message.contains("could not be read"), "{op}: {message}");
        assert!(
            message.contains("\"owner_grants\": true in"),
            "{op}: {message}"
        );
    }
    support::owner_grants(&c.state(), true);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o644)).unwrap();
    let (op, frame) = &owner_grant_vectors()[0];
    let reply = c.send(frame);
    assert_eq!(reply["outcome"]["code"], "owner_grant_off", "{op}: {reply}");
}

/// The refusal's wire frame, pinned in `tests/golden/frames/`.
#[test]
fn the_refusal_frame_is_pinned() {
    let c = Coordinator::start("frame");
    let frame =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/compact-command-v10.json"))
            .unwrap();
    let mut reply = c.send(&frame);
    let message = reply["outcome"]["message"]
        .as_str()
        .unwrap()
        .replace(c.state().to_str().unwrap(), "$STATE");
    reply["outcome"]["message"] = Value::String(message);
    golden::check(
        "frames/owner-grant-off.json",
        &format!("{}\n", serde_json::to_string_pretty(&reply).unwrap()),
    );
}

fn remote_enable_refusal(c: &Coordinator) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("COLUMNS", "80")
        .arg("--state-dir")
        .arg(c.state())
        .args([
            "remote",
            "enable",
            "app",
            "--name",
            "owner",
            "--request-id",
            "r1",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("owner_grant_off"), "{text}");
    assert!(
        text.contains(c.state().join("config.json").to_str().unwrap()),
        "{text}"
    );
    assert!(text.contains("0600"), "{text}");
    assert!(
        text.lines().all(|line| line.chars().count() <= 80),
        "{text}"
    );
    text
}

fn check_shell_repair(c: &Coordinator, command: &str) {
    let result = Command::new("sh")
        .args(["-c", command])
        .current_dir(c.state())
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let config = c.state().join("config.json");
    assert_eq!(
        fs::metadata(&config).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let json: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
    assert_eq!(json, serde_json::json!({"owner_grants": true}));
}

#[test]
fn missing_config_refusal_creates_owner_only_json_from_its_shell_line() {
    let c = Coordinator::start("missing");
    let text = remote_enable_refusal(&c);
    let create = text
        .lines()
        .find(|line| line.contains("umask 077"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(create.contains(r#"{"owner_grants": true}"#), "{text}");
    check_shell_repair(&c, create);
}

#[test]
fn public_config_refusal_names_the_mode_and_repairs_it_from_its_shell_line() {
    let c = Coordinator::start("public");
    let config = c.state().join("config.json");
    support::owner_grants(&c.state(), true);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o644)).unwrap();
    let text = remote_enable_refusal(&c);
    assert!(text.contains("0644"), "{text}");
    let repair = text
        .lines()
        .find(|line| line.starts_with("chmod "))
        .unwrap_or_else(|| panic!("{text}"));
    check_shell_repair(&c, repair);
}

fn write_confirmation(state: &Path, request_id: &str, command: &Value) {
    let path = state.join("owner-confirm.json");
    let body = serde_json::json!({"request_id": request_id, "command": command});
    fs::write(&path, serde_json::to_vec(&body).unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn an_owner_confirmation_carries_out_the_one_request_it_names_once() {
    let c = Coordinator::start("confirm");
    let config = c.state().join("config.json");
    let frame = br#"{"version":10,"request_id":"rm-1","command":{"op":"workspace_remove","workspace_id":"app"}}
"#;
    let command = serde_json::json!({"op":"workspace_remove","workspace_id":"app"});

    write_confirmation(&c.state(), "rm-other", &command);
    assert_refused(&c.send(frame), "workspace_remove", &config);
    write_confirmation(
        &c.state(),
        "rm-1",
        &serde_json::json!({"op":"workspace_remove","workspace_id":"other"}),
    );
    assert_refused(&c.send(frame), "workspace_remove", &config);

    write_confirmation(&c.state(), "rm-1", &command);
    let reply = c.send(frame);
    assert_ne!(reply["outcome"]["code"], "owner_grant_off", "{reply}");
    assert!(
        !c.state().join("owner-confirm.json").exists(),
        "a confirmation is used up by the request it names"
    );
    assert_refused(&c.send(frame), "workspace_remove", &config);
    let log = fs::read_to_string(c.base.join("daemon.log")).unwrap();
    assert!(
        log.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|line| line["event"] == "owner_grant_confirmed" && line["request_id"] == "rm-1"),
        "{log}"
    );
}

#[test]
fn a_confirmation_others_can_write_confirms_nothing() {
    let c = Coordinator::start("confirm-public");
    let frame = br#"{"version":10,"request_id":"rm-1","command":{"op":"workspace_remove","workspace_id":"app"}}
"#;
    write_confirmation(
        &c.state(),
        "rm-1",
        &serde_json::json!({"op":"workspace_remove","workspace_id":"app"}),
    );
    fs::set_permissions(
        c.state().join("owner-confirm.json"),
        fs::Permissions::from_mode(0o622),
    )
    .unwrap();
    assert_refused(
        &c.send(frame),
        "workspace_remove",
        &c.state().join("config.json"),
    );
}

fn cli(c: &Coordinator, args: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(c.state())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn workspace_listed(c: &Coordinator, id: &str) -> bool {
    let output = cli(c, &["workspace", "list", "--json"], b"");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .contains(&format!("\"{id}\""))
}

fn add_workspace(c: &Coordinator, id: &str) {
    let root = c.base.join(id);
    fs::create_dir_all(&root).unwrap();
    let request_id = format!("add-{id}");
    let output = cli(
        c,
        &[
            "workspace",
            "add",
            id,
            root.to_str().unwrap(),
            "--request-id",
            &request_id,
        ],
        b"",
    );
    assert!(output.status.success(), "{output:?}");
    assert!(workspace_listed(c, id));
}

#[test]
fn an_agent_without_a_terminal_gets_the_refusal_and_no_prompt_even_with_yes_piped_in() {
    let c = Coordinator::start("agent");
    add_workspace(&c, "app");
    let output = cli(
        &c,
        &[
            "workspace",
            "remove",
            "app",
            "--apply",
            "--request-id",
            "r1",
        ],
        b"yes\n",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let (stdout, stderr) = (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    );
    assert!(stdout.contains("owner_grant_off"), "{stdout}");
    assert!(!stdout.contains("Type yes"), "{stdout}");
    assert!(!stderr.contains("Type yes"), "{stderr}");
    assert!(!c.state().join("owner-confirm.json").exists());
    assert!(workspace_listed(&c, "app"));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn typed_at_a_script_pseudo_terminal_after_the_prompt(
    c: &Coordinator,
    args: &[&str],
    answer: &[u8],
) -> String {
    let binary = env!("CARGO_BIN_EXE_langspan");
    let state = c.state();
    let mut command = Command::new("script");
    #[cfg(target_os = "macos")]
    command
        .args(["-q", "/dev/null", binary, "--state-dir"])
        .arg(&state)
        .args(args);
    #[cfg(target_os = "linux")]
    {
        let quoted: Vec<String> = [binary, "--state-dir", state.to_str().unwrap()]
            .iter()
            .chain(args)
            .map(|word| format!("'{word}'"))
            .collect();
        command.args(["-qec", &quoted.join(" "), "/dev/null"]);
    }
    let mut child = command
        .env("LANGSPAN_AUTOSTART", "off")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (mut stdin, mut stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let mut shown = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = std::io::Read::read(&mut stdout, &mut chunk).unwrap();
        shown.extend_from_slice(&chunk[..read]);
        if read == 0 || String::from_utf8_lossy(&shown).contains("as the owner: ") {
            break;
        }
    }
    let _ = stdin.write_all(answer);
    let _ = stdin.flush();
    std::io::Read::read_to_end(&mut stdout, &mut shown).unwrap();
    drop(stdin);
    child.wait().unwrap();
    String::from_utf8_lossy(&shown).into_owned()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn the_owner_at_a_terminal_confirms_with_yes_or_declines_and_keeps_the_refusal() {
    let c = Coordinator::start("tty");
    add_workspace(&c, "app");
    let remove = [
        "workspace",
        "remove",
        "app",
        "--apply",
        "--request-id",
        "r1",
    ];

    let declined = typed_at_a_script_pseudo_terminal_after_the_prompt(&c, &remove, b"no\n");
    assert!(
        declined.contains("ends a workspace's sessions, notes and messages"),
        "{declined}"
    );
    assert!(declined.contains("Type yes"), "{declined}");
    assert!(declined.contains("owner_grant_off"), "{declined}");
    assert!(workspace_listed(&c, "app"), "{declined}");
    assert!(!c.state().join("owner-confirm.json").exists());

    let confirmed = typed_at_a_script_pseudo_terminal_after_the_prompt(&c, &remove, b"yes\n");
    assert!(confirmed.contains("Type yes"), "{confirmed}");
    assert!(!confirmed.contains("owner_grant_off"), "{confirmed}");
    assert!(!workspace_listed(&c, "app"), "{confirmed}");
    assert!(!c.state().join("owner-confirm.json").exists());
}
