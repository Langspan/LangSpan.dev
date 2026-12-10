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

fn confirmation_path(state: &Path, request_id: &str) -> PathBuf {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(request_id.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    state.join(format!("owner-confirm-{hex}.json"))
}

fn now_ms() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

fn write_confirmation_created_at(
    state: &Path,
    request_id: &str,
    command: &Value,
    created_ms: u64,
) -> PathBuf {
    let path = confirmation_path(state, request_id);
    let body =
        serde_json::json!({"request_id": request_id, "command": command, "created_ms": created_ms});
    fs::write(&path, serde_json::to_vec(&body).unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    path
}

fn write_confirmation(state: &Path, request_id: &str, command: &Value) -> PathBuf {
    write_confirmation_created_at(state, request_id, command, now_ms())
}

fn remove_frame(request_id: &str, workspace: &str) -> Vec<u8> {
    format!("{{\"version\":10,\"request_id\":\"{request_id}\",\"command\":{{\"op\":\"workspace_remove\",\"workspace_id\":\"{workspace}\"}}}}\n").into_bytes()
}

fn remove_command(workspace: &str) -> Value {
    serde_json::json!({"op":"workspace_remove","workspace_id": workspace})
}

#[test]
fn an_owner_confirmation_carries_out_the_one_request_it_names_once() {
    let c = Coordinator::start("confirm");
    let config = c.state().join("config.json");
    let frame = remove_frame("rm-1", "app");

    let other_id = write_confirmation(&c.state(), "rm-other", &remove_command("app"));
    assert_refused(&c.send(&frame), "workspace_remove", &config);
    assert!(other_id.exists(), "another request's confirmation is kept");
    write_confirmation(&c.state(), "rm-1", &remove_command("other"));
    assert_refused(&c.send(&frame), "workspace_remove", &config);

    let mine = write_confirmation(&c.state(), "rm-1", &remove_command("app"));
    let reply = c.send(&frame);
    assert_ne!(reply["outcome"]["code"], "owner_grant_off", "{reply}");
    assert!(
        !mine.exists(),
        "a confirmation is used up by the request it names"
    );
    assert_refused(&c.send(&frame), "workspace_remove", &config);
    let log = fs::read_to_string(c.base.join("daemon.log")).unwrap();
    assert!(
        log.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|line| line["event"] == "owner_grant_confirmed" && line["request_id"] == "rm-1"),
        "{log}"
    );
}

#[test]
fn concurrent_confirmations_of_two_requests_each_carry_out_their_own() {
    let c = Coordinator::start("confirm-two");
    let first = write_confirmation(&c.state(), "rm-a", &remove_command("a"));
    let second = write_confirmation(&c.state(), "rm-b", &remove_command("b"));
    assert_ne!(first, second);
    for (id, workspace) in [("rm-a", "a"), ("rm-b", "b")] {
        let reply = c.send(&remove_frame(id, workspace));
        assert_ne!(reply["outcome"]["code"], "owner_grant_off", "{id}: {reply}");
    }
    assert!(!first.exists() && !second.exists());
}

#[test]
fn a_confirmation_older_than_thirty_seconds_is_refused_and_removed() {
    let c = Coordinator::start("confirm-stale");
    let stale = write_confirmation_created_at(
        &c.state(),
        "read",
        &remove_command("app"),
        now_ms() - 31_000,
    );
    assert_refused(
        &c.send(&remove_frame("read", "app")),
        "workspace_remove",
        &c.state().join("config.json"),
    );
    assert!(!stale.exists(), "a stale confirmation is removed");
    let future = write_confirmation_created_at(
        &c.state(),
        "read",
        &remove_command("app"),
        now_ms() + 120_000,
    );
    assert_refused(
        &c.send(&remove_frame("read", "app")),
        "workspace_remove",
        &c.state().join("config.json"),
    );
    assert!(
        !future.exists(),
        "a confirmation from the future is removed"
    );
}

#[test]
fn a_confirmation_others_can_write_confirms_nothing() {
    let c = Coordinator::start("confirm-public");
    let path = write_confirmation(&c.state(), "rm-1", &remove_command("app"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o622)).unwrap();
    assert_refused(
        &c.send(&remove_frame("rm-1", "app")),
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
    assert_no_confirmation_left(&c);
    assert!(workspace_listed(&c, "app"));
}

#[track_caller]
fn assert_no_confirmation_left(c: &Coordinator) {
    let left: Vec<String> = fs::read_dir(c.state())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("owner-confirm"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(target_os = "macos")]
fn script_under_a_pseudo_terminal(argv: &[&str]) -> Command {
    let mut command = Command::new("script");
    command.args(["-q", "/dev/null"]).args(argv);
    command
}

#[cfg(target_os = "linux")]
fn script_under_a_pseudo_terminal(argv: &[&str]) -> Command {
    let quoted: Vec<String> = argv
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
        .collect();
    let mut command = Command::new("script");
    command.args([
        "--quiet",
        "--return",
        "--command",
        &quoted.join(" "),
        "/dev/null",
    ]);
    command
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn script_is_available() -> bool {
    let found = script_under_a_pseudo_terminal(&["true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    let required = std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_some_and(|v| v == "1");
    assert!(
        found || !required,
        "LANGSPAN_REQUIRE_TOOLS=1 needs `script` (util-linux on Linux) to run this test; install it, or unset the variable to skip"
    );
    if !found {
        eprintln!("skipped: `script` is not available on this machine");
    }
    found
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn typed_at_a_script_pseudo_terminal_after_the_prompt(
    c: &Coordinator,
    args: &[&str],
    answer: &[u8],
) -> String {
    let state = c.state();
    let argv: Vec<&str> = [
        env!("CARGO_BIN_EXE_langspan"),
        "--state-dir",
        state.to_str().unwrap(),
    ]
    .into_iter()
    .chain(args.iter().copied())
    .collect();
    let mut child = script_under_a_pseudo_terminal(&argv)
        .env("LANGSPAN_AUTOSTART", "off")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (mut stdin, mut stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let (chunks, received) = std::sync::mpsc::channel::<Vec<u8>>();
    let reader = std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        while let Ok(read @ 1..) = std::io::Read::read(&mut stdout, &mut chunk) {
            if chunks.send(chunk[..read].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut shown = Vec::new();
    let mut read_until = |done: &dyn Fn(&[u8]) -> bool, shown: &mut Vec<u8>| loop {
        if done(shown) {
            return true;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match received.recv_timeout(left) {
            Ok(chunk) => shown.extend_from_slice(&chunk),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                panic!(
                    "the command under `script` did not finish within 60 s; its terminal showed:\n{}",
                    String::from_utf8_lossy(shown)
                );
            }
        }
    };
    let prompted = |shown: &[u8]| String::from_utf8_lossy(shown).contains("as the owner: ");
    if read_until(&prompted, &mut shown) {
        let _ = stdin.write_all(answer);
        let _ = stdin.flush();
    }
    let stdin_open_until_exit_because_macos_script_passes_eof_before_the_answer = stdin;
    read_until(&|_: &[u8]| false, &mut shown);
    drop(stdin_open_until_exit_because_macos_script_passes_eof_before_the_answer);
    reader.join().unwrap();
    child.wait().unwrap();
    String::from_utf8_lossy(&shown).into_owned()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn the_owner_at_a_terminal_confirms_with_yes_or_declines_and_keeps_the_refusal() {
    if !script_is_available() {
        return;
    }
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
    assert_no_confirmation_left(&c);

    let confirmed = typed_at_a_script_pseudo_terminal_after_the_prompt(&c, &remove, b"yes\n");
    assert!(confirmed.contains("Type yes"), "{confirmed}");
    assert!(!confirmed.contains("owner_grant_off"), "{confirmed}");
    assert!(!workspace_listed(&c, "app"), "{confirmed}");
    assert_no_confirmation_left(&c);
}

fn auto_check_shown(c: &Coordinator) -> String {
    let output = cli(c, &["check", "auto", "app", "--json"], b"");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const ENABLE_AUTO_CHECK: [&str; 7] = ["check", "auto", "app", "--name", "unit", "--", "true"];

#[test]
fn check_auto_without_a_terminal_gets_the_refusal_and_no_prompt() {
    let c = Coordinator::start("auto-agent");
    add_workspace(&c, "app");
    let output = cli(&c, &ENABLE_AUTO_CHECK, b"yes\n");
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.contains("owner_grant_off"), "{text}");
    assert!(!text.contains("Type yes"), "{text}");
    assert_no_confirmation_left(&c);
    assert!(!auto_check_shown(&c).contains("\"unit\""));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn check_auto_at_a_terminal_is_confirmed_with_yes() {
    if !script_is_available() {
        return;
    }
    let c = Coordinator::start("auto-tty");
    add_workspace(&c, "app");
    let declined =
        typed_at_a_script_pseudo_terminal_after_the_prompt(&c, &ENABLE_AUTO_CHECK, b"no\n");
    assert!(
        declined.contains("runs a program after a session's writes"),
        "{declined}"
    );
    assert!(declined.contains("owner_grant_off"), "{declined}");
    assert!(!auto_check_shown(&c).contains("\"unit\""), "{declined}");

    let confirmed =
        typed_at_a_script_pseudo_terminal_after_the_prompt(&c, &ENABLE_AUTO_CHECK, b"yes\n");
    assert!(!confirmed.contains("owner_grant_off"), "{confirmed}");
    assert!(auto_check_shown(&c).contains("\"unit\""), "{confirmed}");
    assert_no_confirmation_left(&c);
}
