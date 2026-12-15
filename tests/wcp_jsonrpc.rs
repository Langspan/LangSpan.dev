#![cfg(unix)]

mod support;

use langspan::{ipc::client, protocol::Request};
use langspan_core::{
    ChangeKind, CheckResult, Command, FileKind, FileState, KeyedWrite, ObservedFile, Outcome,
    SemanticStatus, ToolIdentity, UnitKey,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::mpsc,
    time::Duration,
};

struct WcpDaemon {
    root: PathBuf,
    child: Option<support::Owned>,
}

impl WcpDaemon {
    fn new(name: &str) -> Self {
        let root = support::scratch_dir(name);
        fs::create_dir(root.join("workspace")).unwrap();
        Self { root, child: None }
    }

    fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }

    fn start(&mut self, env: &[(&str, &str)]) {
        self.child = Some(support::Owned::spawn(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .env_remove("LANGSPAN_TEST_SCAN_EVERY_MS")
                .envs(env.iter().copied())
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
        ));
        let state_dir = self.state_dir();
        support::wait_until("daemon ready", Duration::from_secs(20), || {
            client::call(&state_dir, &Request::new("ready", Command::Status)).is_ok()
        });
    }

    fn call_legacy(&self, id: &str, command: Command) -> langspan::protocol::Response {
        client::call(&self.state_dir(), &Request::new(id, command)).unwrap()
    }
}

impl Drop for WcpDaemon {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            child.stop();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn ipc_rpc(state_dir: &Path, request: &Value) -> Value {
    let mut stream = UnixStream::connect(state_dir.join("daemon.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    writeln!(stream, "{request}").unwrap();
    stream.flush().unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("invalid json `{line}`: {e}"))
}

#[test]
fn wcp_initialize_negotiates_version_and_live_capabilities_over_ipc_and_stdio() {
    let mut daemon = WcpDaemon::new("ls-wcp-init");
    daemon.start(&[]);

    let reply = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "wcp/initialize",
            "params": {"protocolVersion": "0.1", "clientInfo": {"name": "test"}}
        }),
    );
    assert_eq!(reply["jsonrpc"], json!("2.0"));
    assert_eq!(reply["id"], json!(1));
    assert_eq!(reply["result"]["door"], json!("two-way"));
    let summary = reply["result"]["summary"].as_str().unwrap();
    assert!(!summary.is_empty() && summary.len() <= 512, "{summary}");
    let structured = &reply["result"]["structured"];
    assert_eq!(structured["protocolVersion"], json!("0.1"));
    assert_eq!(structured["capabilities"]["leases"]["file"], json!("built"));
    assert_eq!(
        structured["capabilities"]["leases"]["task"],
        json!("planned")
    );
    assert_eq!(
        structured["capabilities"]["leases"]["build"],
        json!("planned")
    );
    assert_eq!(structured["capabilities"]["handoffs"], json!("built"));
    assert_eq!(structured["capabilities"]["gates"], json!("built"));
    assert_eq!(structured["capabilities"]["events"], json!("built"));
    assert_eq!(structured["capabilities"]["skills"], json!("built"));
    assert!(
        structured["capabilities"]["conflicts"]
            .get("semantic")
            .is_none()
    );

    let bad_ver = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "wcp/initialize",
            "params": {"protocolVersion": "9.9"}
        }),
    );
    assert_eq!(bad_ver["error"]["code"], json!(-32004));
    assert_eq!(bad_ver["error"]["message"], json!("UNSUPPORTED_VERSION"));
    assert!(bad_ver["error"]["data"]["summary"].is_string());

    let mut child = support::Owned::spawn(
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["wcp", "--state-dir"])
            .arg(daemon.state_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    {
        let stdin = child.child().stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": "s1", "method": "wcp/initialize", "params": {"protocolVersion": "0.1"}})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": "s2", "method": "state/snapshot", "params": {}})
        )
        .unwrap();
    }
    let output = child.wait_with_output();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    assert_eq!(lines[0]["id"], json!("s1"));
    assert_eq!(
        lines[0]["result"]["structured"]["protocolVersion"],
        json!("0.1")
    );
    assert_eq!(lines[1]["id"], json!("s2"));
    let snap = &lines[1]["result"]["structured"]["summary"];
    assert_eq!(
        snap["active"].as_u64().unwrap()
            + snap["waiting"].as_u64().unwrap()
            + snap["needs_human"].as_u64().unwrap(),
        snap["total"].as_u64().unwrap()
    );
}

#[test]
fn wcp_namespaces_errors_and_notifications_work_over_ipc() {
    let mut daemon = WcpDaemon::new("ls-wcp-ns");
    daemon.start(&[]);
    assert!(matches!(
        daemon
            .call_legacy(
                "ws",
                Command::WorkspaceRegister {
                    workspace_id: "w".into(),
                    root: daemon.root.join("workspace").to_str().unwrap().into(),
                }
            )
            .outcome,
        Outcome::Workspace { .. }
    ));

    let reg_a = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "sessions/register",
            "params": {"session_id": "claude-code.a", "workspace_id": "w", "request_id": "reg-a"}
        }),
    );
    assert_eq!(
        reg_a["result"]["structured"]["session"]["session_id"],
        json!("claude-code.a")
    );
    assert_eq!(reg_a["result"]["door"], json!("two-way"));

    let _ = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "sessions/register",
            "params": {"session_id": "codex.b", "workspace_id": "w", "request_id": "reg-b"}
        }),
    );

    let listed = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc": "2.0", "id": 3, "method": "sessions/list", "params": {}}),
    );
    assert_eq!(
        listed["result"]["structured"]["sessions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let shown = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc": "2.0", "id": 4, "method": "sessions/show", "params": {"session_id": "claude-code.a"}}),
    );
    assert_eq!(
        shown["result"]["structured"]["session"]["session_id"],
        json!("claude-code.a")
    );

    let planned = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "leases/acquire",
            "params": {"session_id": "claude-code.a", "kind": "task", "paths": ["src/a.rs"]}
        }),
    );
    assert_eq!(planned["error"]["code"], json!(-32602));

    let too_many_paths: Vec<String> = (0..100).map(|i| format!("src/f{i}.rs")).collect();
    let budget = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "leases/acquire",
            "params": {"session_id": "claude-code.a", "paths": too_many_paths, "request_id": "too-many"}
        }),
    );
    assert_eq!(budget["error"]["code"], json!(-32002));
    assert_eq!(budget["error"]["message"], json!("BUDGET_EXCEEDED"));

    let lease = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "leases/acquire",
            "params": {"session_id": "claude-code.a", "paths": ["src/a.rs"], "ttl_ms": 30000, "request_id": "acq-a"}
        }),
    );
    let lease_id = lease["result"]["structured"]["lease"]["lease_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let conflict = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "leases/acquire",
            "params": {"session_id": "codex.b", "paths": ["src/a.rs"], "ttl_ms": 30000, "request_id": "acq-b"}
        }),
    );
    assert_eq!(conflict["error"]["code"], json!(-32001));
    assert_eq!(conflict["error"]["message"], json!("LEASE_CONFLICT"));
    assert_eq!(
        conflict["error"]["data"]["structured"]["holders"][0]["session_id"],
        json!("claude-code.a")
    );
    assert!(conflict["error"]["data"]["structured"]["retry_after_ms"].is_number());

    let leases = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc": "2.0", "id": 9, "method": "leases/list", "params": {"session_id": "claude-code.a"}}),
    );
    assert_eq!(
        leases["result"]["structured"]["leases"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let released = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "leases/release",
            "params": {"session_id": "claude-code.a", "lease_id": lease_id, "request_id": "rel-a"}
        }),
    );
    assert_eq!(
        released["result"]["structured"]["lease_id"],
        json!(lease_id)
    );

    let handoff = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "handoffs/create",
            "params": {"session_id": "claude-code.a", "text": "finish parser tests", "paths": ["src/a.rs"], "request_id": "ho-1"}
        }),
    );
    assert_eq!(handoff["result"]["door"], json!("two-way"));

    let handoffs = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc": "2.0", "id": 12, "method": "handoffs/list", "params": {"workspace_id": "w"}}),
    );
    assert_eq!(
        handoffs["result"]["structured"]["handoffs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let tree_oid = "a".repeat(40);
    let stale_gate = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "gates/verify",
            "params": {"workspace_id": "w", "name": "ci", "tree_oid": tree_oid}
        }),
    );
    assert_eq!(stale_gate["error"]["code"], json!(-32003));
    assert_eq!(stale_gate["error"]["message"], json!("STALE_OID"));

    assert!(matches!(
        daemon
            .call_legacy(
                "rec-check",
                Command::RecordCheck {
                    workspace_id: "w".into(),
                    name: "ci".into(),
                    command: "cargo test".into(),
                    tree_oid: tree_oid.clone(),
                    head_oid: Some("b".repeat(40)),
                    inputs: Vec::new(),
                    result: CheckResult::Passed {},
                    duration_ms: 100,
                    report: None,
                    tests: None,
                    rerun: None,
                    writes_before: None,
                    command_id: None,
                    symbol_findings: None,
                }
            )
            .outcome,
        Outcome::CheckRecorded { .. }
    ));

    let gate_pass = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "gates/verify",
            "params": {"workspace_id": "w", "name": "ci", "tree_oid": tree_oid, "door": "two-way"}
        }),
    );
    assert_eq!(gate_pass["result"]["structured"]["verdict"], json!("pass"));
    assert_eq!(gate_pass["result"]["door"], json!("two-way"));

    let gate_hold = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "gates/verify",
            "params": {"workspace_id": "w", "name": "ci", "tree_oid": tree_oid, "door": "one-way"}
        }),
    );
    assert_eq!(gate_hold["result"]["structured"]["verdict"], json!("hold"));
    assert_eq!(gate_hold["result"]["door"], json!("one-way"));

    let gate_status = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "gates/status",
            "params": {"workspace_id": "w", "tree_oid": tree_oid}
        }),
    );
    assert_eq!(
        gate_status["result"]["structured"]["verdict"],
        json!("pass")
    );

    let polled = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc": "2.0", "id": 17, "method": "notifications/poll", "params": {"after_seq": 0, "limit": 10}}),
    );
    let events = polled["result"]["structured"]["events"].as_array().unwrap();
    assert!(!events.is_empty());
    let after_seq = polled["result"]["structured"]["next_seq"].as_u64().unwrap();

    let mut sub_stream = UnixStream::connect(daemon.state_dir().join("daemon.sock")).unwrap();
    sub_stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    writeln!(
        sub_stream,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "notifications/subscribe",
            "params": {"after_seq": after_seq}
        })
    )
    .unwrap();
    sub_stream.flush().unwrap();
    let mut sub_reader = BufReader::new(sub_stream);
    let mut sub_ack = String::new();
    sub_reader.read_line(&mut sub_ack).unwrap();
    let sub_ack: Value = serde_json::from_str(&sub_ack).unwrap();
    assert_eq!(sub_ack["id"], json!(18));
    assert_eq!(sub_ack["result"]["structured"]["subscribed"], json!(true));

    let ended = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 19,
            "method": "sessions/end",
            "params": {"session_id": "codex.b", "request_id": "end-b"}
        }),
    );
    assert_eq!(
        ended["result"]["structured"]["session_id"],
        json!("codex.b")
    );

    let mut notif_line = String::new();
    sub_reader.read_line(&mut notif_line).unwrap();
    let notif: Value = serde_json::from_str(&notif_line).unwrap();
    assert_eq!(notif["jsonrpc"], json!("2.0"));
    assert!(notif.get("id").is_none());
    assert_eq!(notif["method"], json!("notifications/event"));
    assert!(notif["params"]["structured"]["seq"].as_u64().unwrap() > after_seq);
    assert!(notif["params"]["summary"].is_string());
}

#[test]
fn wcp_advertises_and_enforces_semantic_conflict_32005() {
    let source = "pub struct Clock;\npub(crate) struct Local;\n";
    let mut daemon = WcpDaemon::new("ls-wcp-sem");
    let root = daemon.root.join("workspace");
    support::git(&root, &["init", "-q"]);
    for (file, body) in [
        ("api.rs", source),
        ("lib.rs", "mod api; mod caller;"),
        (
            "caller.rs",
            "use crate::api::{Clock, Local};\nfn run(_: Clock, _: Local) {}",
        ),
    ] {
        fs::write(root.join(file), body).unwrap();
    }
    support::git(&root, &["add", "api.rs", "lib.rs", "caller.rs"]);
    support::git(&root, &["commit", "-qm", "fixture"]);
    daemon.start(&[
        ("LANGSPAN_TEST_SCAN_EVERY_MS", "40"),
        ("LANGSPAN_TEST_SEMANTIC_BLOCKING", "1"),
    ]);

    let init = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "wcp/initialize",
            "params": {"protocolVersion": "0.1"}
        }),
    );
    assert_eq!(
        init["result"]["structured"]["capabilities"]["conflicts"]["semantic"],
        json!({"maxHops": 1, "mode": "block"})
    );

    assert!(matches!(
        daemon
            .call_legacy(
                "ws",
                Command::WorkspaceRegister {
                    workspace_id: "w".into(),
                    root: root.to_str().unwrap().into(),
                }
            )
            .outcome,
        Outcome::Workspace { .. }
    ));
    for id in ["alice", "bob"] {
        assert!(matches!(
            daemon
                .call_legacy(
                    id,
                    Command::SessionRegister {
                        session_id: id.into(),
                        workspace_id: "w".into(),
                        parent: None,
                        headless: false,
                    }
                )
                .outcome,
            Outcome::Session { .. }
        ));
    }
    support::wait_until("warm semantic index", Duration::from_secs(20), || {
        matches!(
            daemon.call_legacy("status", Command::Status).outcome,
            Outcome::Status {
                summary: Some(summary),
                ..
            } if summary.semantic_status.get("w") == Some(&SemanticStatus::Warm)
        )
    });

    let digest: String = Sha256::digest(source.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(matches!(
        daemon
            .call_legacy(
                "hold-clock",
                Command::AdmitTool {
                    session_id: "alice".into(),
                    paths: vec!["api.rs".into()],
                    ttl_ms: 60_000,
                    operation: ToolIdentity {
                        operation_id: "holder".into(),
                        source: "test".into(),
                        tool: "Edit".into(),
                        input_digest: digest.clone(),
                    },
                    base: vec![ObservedFile {
                        path: "api.rs".into(),
                        state: FileState::Present {
                            digest: digest.clone(),
                            kind: FileKind::Regular,
                        },
                    }],
                    regions: vec![],
                    overwrites: vec![],
                    whole_file: vec![],
                    keys: vec![KeyedWrite {
                        key: UnitKey::Symbol {
                            path: "api.rs".into(),
                            symbol: vec!["Clock".into()],
                        },
                        kind: ChangeKind::SignatureChange,
                        base_version: 0,
                        base_hash: digest.clone(),
                        observed_hash: digest,
                        renamed_to: None,
                    }],
                    called: vec![],
                    git_ignored: None,
                }
            )
            .outcome,
        Outcome::Admitted { .. }
    ));

    let sem = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "leases/acquire",
            "params": {"session_id": "bob", "paths": ["caller.rs"], "ttl_ms": 60000, "request_id": "sem-bob"}
        }),
    );
    assert_eq!(sem["error"]["code"], json!(-32005));
    assert_eq!(sem["error"]["message"], json!("SEMANTIC_CONFLICT"));
    assert_eq!(
        sem["error"]["data"]["structured"]["holder_session_id"],
        json!("alice")
    );
    assert_eq!(sem["error"]["data"]["structured"]["symbol"], json!("Clock"));
    assert_eq!(sem["error"]["data"]["structured"]["edge"]["hops"], json!(1));
    assert!(sem["error"]["data"]["summary"].is_string());
}

#[test]
fn wcp_batches_reject_malformed_frames_and_deliver_stdio_notifications() {
    let mut daemon = WcpDaemon::new("ls-wcp-batch");
    daemon.start(&[]);
    assert!(matches!(
        daemon
            .call_legacy(
                "ws",
                Command::WorkspaceRegister {
                    workspace_id: "w".into(),
                    root: daemon.root.join("workspace").to_str().unwrap().into(),
                }
            )
            .outcome,
        Outcome::Workspace { .. }
    ));

    let bad_version = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc": "1.0", "id": 1, "method": "wcp/initialize", "params": {}}),
    );
    assert_eq!(bad_version["error"]["code"], json!(-32600));
    assert_eq!(bad_version["error"]["message"], json!("INVALID_REQUEST"));

    let unknown = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc": "2.0", "id": 2, "method": "no/such", "params": {}}),
    );
    assert_eq!(unknown["error"]["code"], json!(-32601));
    assert_eq!(unknown["error"]["message"], json!("METHOD_NOT_FOUND"));

    let empty = ipc_rpc(&daemon.state_dir(), &json!([]));
    assert_eq!(empty["error"]["code"], json!(-32600));
    assert_eq!(empty["id"], json!(Value::Null));

    let broken = ipc_rpc_raw(&daemon.state_dir(), "{\"jsonrpc\":\"2.0\",\"id\":3,");
    assert_eq!(broken["error"]["code"], json!(-32700));
    assert_eq!(broken["error"]["message"], json!("PARSE_ERROR"));

    let batch = ipc_rpc(
        &daemon.state_dir(),
        &json!([
            {"jsonrpc": "2.0", "id": "snap", "method": "state/snapshot", "params": {}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": "missing", "method": "no/such", "params": {}}
        ]),
    );
    let replies = batch.as_array().unwrap();
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["id"], json!("snap"));
    let summary = &replies[0]["result"]["structured"]["summary"];
    assert_eq!(
        summary["active"].as_u64().unwrap()
            + summary["waiting"].as_u64().unwrap()
            + summary["needs_human"].as_u64().unwrap(),
        summary["total"].as_u64().unwrap()
    );
    assert_eq!(replies[1]["id"], json!("missing"));
    assert_eq!(replies[1]["error"]["code"], json!(-32601));

    let polled = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc":"2.0","id":"poll","method":"notifications/poll","params":{"after_seq":0,"limit":50}}),
    );
    let after = polled["result"]["structured"]["next_seq"].as_u64().unwrap();
    let mut child = support::Owned::spawn(
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["wcp", "--state-dir"])
            .arg(daemon.state_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let stdin = child.child().stdin.as_mut().unwrap();
    writeln!(stdin, "{{").unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":"sub","method":"notifications/subscribe","params":{"after_seq":after}})
    )
    .unwrap();
    stdin.flush().unwrap();
    let (tx, rx) = mpsc::channel();
    let stdout = child.child().stdout.take().unwrap();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let parse =
        serde_json::from_str::<Value>(rx.recv_timeout(Duration::from_secs(8)).unwrap().trim())
            .unwrap();
    assert_eq!(parse["error"]["code"], json!(-32700));
    let ack =
        serde_json::from_str::<Value>(rx.recv_timeout(Duration::from_secs(8)).unwrap().trim())
            .unwrap();
    assert_eq!(ack["id"], json!("sub"));
    assert_eq!(ack["result"]["structured"]["subscribed"], json!(true));
    let registered = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "reg",
            "method": "sessions/register",
            "params": {"session_id": "grok.c", "workspace_id": "w", "request_id": "reg-c"}
        }),
    );
    assert_eq!(
        registered["result"]["structured"]["session"]["session_id"],
        json!("grok.c")
    );
    let notif =
        serde_json::from_str::<Value>(rx.recv_timeout(Duration::from_secs(8)).unwrap().trim())
            .unwrap();
    assert!(notif.get("id").is_none(), "{notif}");
    assert_eq!(notif["method"], json!("notifications/event"));
    assert!(notif["params"]["structured"]["seq"].as_u64().unwrap() > after);
    assert!(notif["params"]["summary"].is_string());
    drop(child.child().stdin.take());
    let output = child.wait_with_output();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn ipc_rpc_raw(state_dir: &Path, line: &str) -> Value {
    let mut stream = UnixStream::connect(state_dir.join("daemon.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    writeln!(stream, "{line}").unwrap();
    stream.flush().unwrap();
    let mut got = String::new();
    BufReader::new(stream).read_line(&mut got).unwrap();
    serde_json::from_str(&got).unwrap_or_else(|e| panic!("invalid json `{got}`: {e}"))
}
