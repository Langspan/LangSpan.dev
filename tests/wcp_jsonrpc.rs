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
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener, net::UnixStream},
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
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
                .env_remove("LANGSPAN_TEST_SEMANTIC_BLOCKING_OFF")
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
    assert_eq!(
        structured["capabilities"]["conflicts"]["semantic"],
        json!({"maxHops": 1, "mode": "block"})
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
    daemon.start(&[("LANGSPAN_TEST_SCAN_EVERY_MS", "40")]);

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
                    exclusive_files: false,
                    revalidated_from: Vec::new(),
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

#[test]
fn mutation_keys_are_explicit_so_jsonrpc_ids_cannot_collide() {
    let mut daemon = WcpDaemon::new("ls-wcp-key");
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
    for id in [json!(1), json!("1")] {
        let refused = ipc_rpc(
            &daemon.state_dir(),
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "sessions/register",
                "params": {"session_id": "same", "workspace_id": "w"}
            }),
        );
        assert_eq!(refused["error"]["code"], json!(-32602), "{refused}");
        assert_eq!(refused["id"], id);
    }
    let listed = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc":"2.0","id":"ls","method":"sessions/list","params":{}}),
    );
    let sessions = listed["result"]["structured"]["sessions"]
        .as_array()
        .unwrap();
    assert!(
        sessions.iter().all(|row| row["session_id"] != "same"),
        "{listed}"
    );
    let created = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "sessions/register",
            "params": {"session_id": "same", "workspace_id": "w", "request_id": "durable-1"}
        }),
    );
    assert_eq!(
        created["result"]["structured"]["session"]["session_id"],
        json!("same")
    );
    assert_eq!(created["result"]["replayed"], json!(false));
    let replayed = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "other",
            "method": "sessions/register",
            "params": {"session_id": "same", "workspace_id": "w", "request_id": "durable-1"}
        }),
    );
    assert_eq!(replayed["result"]["replayed"], json!(true), "{replayed}");
    assert_eq!(replayed["id"], json!("other"));
}

#[test]
fn a_wrong_typed_door_is_rejected_before_the_gate() {
    let mut daemon = WcpDaemon::new("ls-wcp-door");
    daemon.start(&[]);
    let tree_oid = "c".repeat(40);
    register_workspace(&daemon);
    record_check(
        &daemon,
        "check-pass",
        &tree_oid,
        "ci",
        CheckResult::Passed {},
    );
    let malformed = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "bad-door",
            "method": "gates/verify",
            "params": {"workspace_id": "w", "name": "ci", "tree_oid": tree_oid, "door": 1}
        }),
    );
    assert_eq!(malformed["error"]["code"], json!(-32602), "{malformed}");
    assert_eq!(malformed["id"], json!("bad-door"));
    assert!(malformed["result"].is_null() || malformed.get("result").is_none());
    let still = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "ok-door",
            "method": "gates/verify",
            "params": {"workspace_id": "w", "name": "ci", "tree_oid": tree_oid, "door": "two-way"}
        }),
    );
    assert_eq!(still["result"]["structured"]["verdict"], json!("pass"));
}

#[test]
fn an_exact_tree_failure_keeps_its_verdict_and_a_stale_receipt_cannot_pass() {
    let mut daemon = WcpDaemon::new("ls-wcp-gate");
    daemon.start(&[]);
    register_workspace(&daemon);
    let tree_oid = "d".repeat(40);
    record_check(
        &daemon,
        "check-fail",
        &tree_oid,
        "ci-fail",
        CheckResult::Failed { exit_code: 2 },
    );
    let failed = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "fail",
            "method": "gates/verify",
            "params": {"workspace_id": "w", "name": "ci-fail", "tree_oid": tree_oid, "door": "two-way"}
        }),
    );
    assert!(failed.get("error").is_none(), "{failed}");
    assert_eq!(failed["result"]["structured"]["verdict"], json!("fail"));
    assert_eq!(failed["result"]["structured"]["ready"], json!(false));
    assert_eq!(
        failed["result"]["structured"]["check"]["result"]["type"],
        json!("failed")
    );
    assert_eq!(
        failed["result"]["structured"]["check"]["result"]["exit_code"],
        json!(2)
    );
    assert!(failed["result"]["request_id"].is_string(), "{failed}");
    record_check(
        &daemon,
        "check-hold",
        &tree_oid,
        "ci-hold",
        CheckResult::Inconclusive {},
    );
    let held = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "hold",
            "method": "gates/verify",
            "params": {"workspace_id": "w", "name": "ci-hold", "tree_oid": tree_oid, "door": "one-way"}
        }),
    );
    assert_eq!(
        held["result"]["structured"]["verdict"],
        json!("hold"),
        "{held}"
    );
    assert_eq!(held["result"]["door"], json!("one-way"));
    record_check(
        &daemon,
        "check-stale",
        &tree_oid,
        "ci-stale",
        CheckResult::Passed {},
    );
    assert!(matches!(
        daemon
            .call_legacy(
                "disk-stale",
                Command::ObserveDisk {
                    workspace_id: "w".into(),
                    path: "src/a.rs".into(),
                    before: Some(FileState::Present {
                        digest: "a".repeat(64),
                        kind: FileKind::Regular,
                    }),
                    after: FileState::Present {
                        digest: "b".repeat(64),
                        kind: FileKind::Regular,
                    },
                    related_operation_ids: Vec::new(),
                }
            )
            .outcome,
        Outcome::DiskObserved { .. }
    ));
    let stale = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "stale-status",
            "method": "gates/status",
            "params": {"workspace_id": "w"}
        }),
    );
    assert_ne!(
        stale["result"]["structured"]["verdict"],
        json!("pass"),
        "{stale}"
    );
    assert_eq!(stale["result"]["structured"]["verdict"], json!("hold"));
}

#[test]
fn a_refused_endpoint_receives_no_request_bytes() {
    let root = support::scratch_dir("ls-wcp-endpoint");
    let state = root.join("state");
    support::private_dir(&state);
    let sock = state.join("daemon.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    fs::set_permissions(&sock, fs::Permissions::from_mode(0o666)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut child = spawn_wcp(&state);
    let lines = stdout_lines(&mut child);
    let stdin = child.child().stdin.as_mut().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":"ask","method":"sessions/list","params":{}})
    )
    .unwrap();
    stdin.flush().unwrap();
    let reply = next_value(&lines);
    assert_eq!(reply["id"], json!("ask"), "{reply}");
    assert!(reply.get("error").is_some(), "{reply}");
    match listener.accept() {
        Ok((mut accepted, _)) => {
            accepted
                .set_read_timeout(Some(Duration::from_millis(200)))
                .unwrap();
            let mut buf = [0u8; 64];
            let got = accepted.read(&mut buf).unwrap_or(0);
            assert_eq!(got, 0, "refused endpoint received request bytes");
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
        Err(error) => panic!("{error}"),
    }
    drop(child);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn stdio_reconnects_after_idle_and_loss_without_resending() {
    let mut daemon = WcpDaemon::new("ls-wcp-reconnect");
    daemon.start(&[]);
    register_workspace(&daemon);
    let mut child = spawn_wcp(&daemon.state_dir());
    let lines = stdout_lines(&mut child);
    let mut idle = UnixStream::connect(daemon.state_dir().join("daemon.sock")).unwrap();
    idle.set_nonblocking(true).unwrap();
    support::wait_for(
        "the daemon to drop an idle first read",
        Duration::from_secs(8),
        || match idle.read(&mut [0u8; 4096]) {
            Ok(0) => Ok(()),
            Ok(read) => Err(format!("read {read} bytes from an idle socket")),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                Err("still open".into())
            }
            Err(error) => Err(error.to_string()),
        },
    );
    let stdin = child.child().stdin.as_mut().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":"late","method":"wcp/initialize","params":{"protocolVersion":"0.1"}})
    )
    .unwrap();
    stdin.flush().unwrap();
    let late = next_value(&lines);
    assert_eq!(late["id"], json!("late"), "{late}");
    assert_eq!(
        late["result"]["structured"]["protocolVersion"],
        json!("0.1")
    );
    daemon.child.take().unwrap().stop();
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc":"2.0",
            "id":"missed",
            "method":"sessions/register",
            "params":{"session_id":"solo","workspace_id":"w","request_id":"once"}
        })
    )
    .unwrap();
    stdin.flush().unwrap();
    let missed = next_value(&lines);
    assert_eq!(missed["id"], json!("missed"), "{missed}");
    assert!(missed.get("error").is_some(), "{missed}");
    daemon.start(&[]);
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":"again","method":"sessions/list","params":{}})
    )
    .unwrap();
    stdin.flush().unwrap();
    let again = next_value(&lines);
    assert!(again.get("result").is_some(), "{again}");
    let rows = again["result"]["structured"]["sessions"]
        .as_array()
        .unwrap();
    assert!(
        rows.iter().all(|row| row["session_id"] != "solo"),
        "{again}"
    );
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc":"2.0",
            "id":"retry",
            "method":"sessions/register",
            "params":{"session_id":"solo","workspace_id":"w","request_id":"once"}
        })
    )
    .unwrap();
    stdin.flush().unwrap();
    let retry = next_value(&lines);
    assert_eq!(
        retry["result"]["structured"]["session"]["session_id"],
        json!("solo"),
        "{retry}"
    );
    assert_eq!(retry["result"]["replayed"], json!(false), "{retry}");
}

#[test]
fn a_lost_coordinator_settles_each_outstanding_id() {
    let root = support::scratch_dir("ls-wcp-lost");
    let state = root.join("state");
    support::private_dir(&state);
    let listener = UnixListener::bind(state.join("daemon.sock")).unwrap();
    fs::set_permissions(state.join("daemon.sock"), fs::Permissions::from_mode(0o600)).unwrap();
    let server = std::thread::spawn(move || {
        let (sock, _) = listener.accept().unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(sock);
        let mut lines = Vec::new();
        for _ in 0..2 {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            lines.push(line);
        }
        lines
    });
    let mut child = spawn_wcp(&state);
    let lines = stdout_lines(&mut child);
    let stdin = child.child().stdin.as_mut().unwrap();
    for id in ["one", "two"] {
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"method":"sessions/list","params":{}})
        )
        .unwrap();
    }
    stdin.flush().unwrap();
    let first = next_value(&lines);
    let second = next_value(&lines);
    assert_eq!(first["id"], json!("one"), "{first}");
    assert_eq!(second["id"], json!("two"), "{second}");
    assert_eq!(first["error"]["code"], json!(-32603));
    assert_eq!(second["error"]["code"], json!(-32603));
    let seen = server.join().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    drop(child);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_full_subscription_pool_keeps_sibling_replies_quiet() {
    let mut daemon = WcpDaemon::new("ls-wcp-pool");
    daemon.start(&[]);
    register_workspace(&daemon);
    let mut held = Vec::new();
    for index in 0..64 {
        let mut stream = UnixStream::connect(daemon.state_dir().join("daemon.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(
            stream,
            "{}",
            json!({"jsonrpc":"2.0","id":index,"method":"notifications/subscribe","params":{}})
        )
        .unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        let ack: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            ack["result"]["structured"]["subscribed"],
            json!(true),
            "{ack}"
        );
        held.push(stream);
    }
    let mut batch_sock = UnixStream::connect(daemon.state_dir().join("daemon.sock")).unwrap();
    batch_sock
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let batch_body = json!([
        {
            "jsonrpc": "2.0",
            "id": "reg",
            "method": "sessions/register",
            "params": {"session_id": "pooled", "workspace_id": "w", "request_id": "pool-reg"}
        },
        {
            "jsonrpc": "2.0",
            "id": "sub",
            "method": "notifications/subscribe",
            "params": {}
        }
    ]);
    writeln!(batch_sock, "{batch_body}").unwrap();
    let mut batch_line = String::new();
    BufReader::new(batch_sock.try_clone().unwrap())
        .read_line(&mut batch_line)
        .unwrap();
    let batch: Value = serde_json::from_str(&batch_line).unwrap();
    let replies = batch.as_array().unwrap_or_else(|| panic!("{batch}"));
    assert_eq!(replies.len(), 2, "{batch}");
    let registered = replies.iter().find(|reply| reply["id"] == "reg").unwrap();
    assert_eq!(
        registered["result"]["structured"]["session"]["session_id"],
        json!("pooled")
    );
    assert_eq!(registered["result"]["request_id"], json!("pool-reg"));
    assert_eq!(registered["result"]["replayed"], json!(false));
    let refused = replies.iter().find(|reply| reply["id"] == "sub").unwrap();
    assert_eq!(refused["error"]["code"], json!(-32002), "{refused}");
    let _ = batch_sock.set_read_timeout(Some(Duration::from_millis(300)));
    ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "later",
            "method": "sessions/register",
            "params": {"session_id": "later", "workspace_id": "w", "request_id": "pool-later"}
        }),
    );
    let mut line = String::new();
    let read = match batch_sock.try_clone() {
        Ok(sock) => BufReader::new(sock).read_line(&mut line).unwrap_or(0),
        Err(_) => 0,
    };
    assert!(read == 0 || !line.contains("notifications/event"), "{line}");
    let admitted = held.last().unwrap();
    let mut admitted_reader = BufReader::new(admitted.try_clone().unwrap());
    let mut saw_later = false;
    for _ in 0..8 {
        let mut event_line = String::new();
        let bytes = admitted_reader.read_line(&mut event_line).unwrap();
        assert!(bytes > 0, "admitted subscriber closed before later event");
        let notif: Value = serde_json::from_str(&event_line).unwrap();
        assert_eq!(notif["method"], json!("notifications/event"), "{notif}");
        assert!(notif.get("id").is_none(), "{notif}");
        if notif["params"]["structured"]["event"]["type"] == "session_registered"
            && notif["params"]["structured"]["event"]["session"]["session_id"] == "later"
        {
            saw_later = true;
            break;
        }
    }
    assert!(saw_later, "admitted subscriber missed later event");
    drop(held);
}

#[test]
fn a_snapshot_cursor_matches_the_summary_revision() {
    let mut daemon = WcpDaemon::new("ls-wcp-cursor");
    daemon.start(&[]);
    register_workspace(&daemon);
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let state = daemon.state_dir();
    let worker = std::thread::spawn(move || {
        let mut n = 0u32;
        while !flag.load(Ordering::Relaxed) && n < 40 {
            n += 1;
            let _ = ipc_rpc(
                &state,
                &json!({
                    "jsonrpc": "2.0",
                    "id": n,
                    "method": "sessions/register",
                    "params": {
                        "session_id": format!("cursor-{n}"),
                        "workspace_id": "w",
                        "request_id": format!("cursor-{n}")
                    }
                }),
            );
        }
    });
    for _ in 0..8 {
        let snap = ipc_rpc(
            &daemon.state_dir(),
            &json!({"jsonrpc":"2.0","id":"snap","method":"state/snapshot","params":{}}),
        );
        let head = snap["result"]["structured"]["head_seq"].as_u64().unwrap();
        let total = snap["result"]["structured"]["summary"]["total"]
            .as_u64()
            .unwrap();
        let polled = ipc_rpc(
            &daemon.state_dir(),
            &json!({"jsonrpc":"2.0","id":"poll","method":"notifications/poll","params":{"after_seq":0,"limit":200}}),
        );
        let events = polled["result"]["structured"]["events"].as_array().unwrap();
        if events.len() == 200 {
            let last = events.last().unwrap()["seq"].as_u64().unwrap();
            assert!(last >= head, "poll page stopped before the snapshot cursor");
        }
        let seen = events
            .iter()
            .filter(|event| {
                event["event"]["type"] == "session_registered"
                    && event["seq"].as_u64().unwrap() <= head
            })
            .count() as u64;
        assert_eq!(seen, total, "snapshot {snap} poll {polled}");
    }
    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}

#[test]
fn a_batch_over_64kib_keeps_each_call_id_and_replay_meta() {
    let mut daemon = WcpDaemon::new("ls-wcp-frame");
    daemon.start(&[]);
    register_workspace(&daemon);
    let probe = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": 999,
            "method": "sessions/register",
            "params": {"session_id": "s999", "workspace_id": "w", "request_id": "q999"}
        }),
    );
    assert!(probe.get("result").is_some(), "{probe}");
    let one_len = serde_json::to_vec(&probe).unwrap().len();
    let mut count = 280usize;
    let requests = loop {
        let requests: Vec<Value> = (0..count)
            .map(|index| {
                json!({
                    "jsonrpc": "2.0",
                    "id": index,
                    "method": "sessions/register",
                    "params": {
                        "session_id": format!("s{index:03}"),
                        "workspace_id": "w",
                        "request_id": format!("q{index:03}")
                    }
                })
            })
            .collect();
        let line = serde_json::to_vec(&Value::Array(requests.clone())).unwrap();
        if line.len() < langspan::protocol::MAX_FRAME_BYTES {
            break requests;
        }
        count -= 1;
        assert!(count > 2, "one register batch cannot fill a frame");
    };
    assert!(
        count * one_len > langspan::protocol::MAX_FRAME_BYTES,
        "count {count} measured reply {one_len}"
    );
    let reply = ipc_batch(&daemon.state_dir(), &Value::Array(requests));
    let items = reply
        .as_array()
        .unwrap_or_else(|| panic!("not an array: {reply}"));
    assert_eq!(items.len(), count, "{reply}");
    assert!(
        items.iter().any(|item| item["error"]["code"] == -32002),
        "every reply fit; measured {one_len} times {count}"
    );
    for (index, item) in items.iter().enumerate() {
        assert_eq!(item["id"], json!(index), "{item}");
        assert_ne!(item["error"]["message"], json!("INVALID_REQUEST"), "{item}");
        let meta = item
            .get("result")
            .or_else(|| item.pointer("/error/data"))
            .unwrap_or_else(|| panic!("no meta: {item}"));
        assert!(meta["replayed"].is_boolean(), "{item}");
        assert_eq!(meta["request_id"], json!(format!("q{index:03}")), "{item}");
        if item["error"]["code"] == -32002 {
            assert_eq!(item["error"]["message"], json!("BUDGET_EXCEEDED"), "{item}");
        }
    }
    let shrunk = items
        .iter()
        .find(|item| item["error"]["code"] == -32002)
        .unwrap();
    let id = shrunk["id"].as_u64().unwrap();
    let again = ipc_rpc(
        &daemon.state_dir(),
        &json!({
            "jsonrpc": "2.0",
            "id": "again",
            "method": "sessions/register",
            "params": {
                "session_id": format!("s{id:03}"),
                "workspace_id": "w",
                "request_id": format!("q{id:03}")
            }
        }),
    );
    assert_eq!(again["result"]["replayed"], json!(true), "{again}");
}

#[test]
fn an_oversized_initialize_batch_is_refused_before_partial_execution() {
    let mut daemon = WcpDaemon::new("ls-wcp-init-batch");
    daemon.start(&[]);
    let make_batch = |count: usize| -> Value {
        Value::Array(
            (0..count)
                .map(|index| {
                    json!({
                        "jsonrpc": "2.0",
                        "id": index,
                        "method": "wcp/initialize",
                        "params": {"protocolVersion": "0.1"}
                    })
                })
                .collect(),
        )
    };
    let fitting = ipc_batch(&daemon.state_dir(), &make_batch(352));
    let items = fitting
        .as_array()
        .unwrap_or_else(|| panic!("expected array for 352 initialize calls: {fitting}"));
    assert_eq!(items.len(), 352, "{fitting}");
    for (index, item) in items.iter().enumerate() {
        assert_eq!(item["id"], json!(index), "{item}");
        assert!(
            item.get("result").is_some() || item["error"]["code"] == -32002,
            "{item}"
        );
    }

    let first_over = ipc_batch(&daemon.state_dir(), &make_batch(353));
    assert_eq!(first_over["id"], Value::Null, "{first_over}");
    assert_eq!(first_over["error"]["code"], json!(-32002), "{first_over}");
    assert_eq!(
        first_over["error"]["message"],
        json!("BUDGET_EXCEEDED"),
        "{first_over}"
    );

    let mut child = spawn_wcp(&daemon.state_dir());
    let batch_400 = make_batch(400);
    let line = format!("{batch_400}\n");
    assert!(line.len() <= langspan::protocol::MAX_FRAME_BYTES);
    {
        let mut stdin = child.child().stdin.take().unwrap();
        stdin.write_all(line.as_bytes()).unwrap();
        stdin.flush().unwrap();
    }
    let output = child.wait_with_output();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    let reply: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(reply["id"], Value::Null, "{reply}");
    assert_eq!(reply["error"]["code"], json!(-32002), "{reply}");
    assert_eq!(
        reply["error"]["message"],
        json!("BUDGET_EXCEEDED"),
        "{reply}"
    );
}

#[test]
fn an_oversized_mutation_batch_executes_nothing() {
    let mut daemon = WcpDaemon::new("ls-wcp-mut-batch");
    daemon.start(&[]);
    register_workspace(&daemon);
    for (count, prefix) in [(291usize, "a"), (320usize, "b")] {
        let requests = Value::Array(
            (0..count)
                .map(|index| {
                    json!({
                        "jsonrpc": "2.0",
                        "id": index,
                        "method": "sessions/register",
                        "params": {
                            "session_id": format!("{prefix}{index:03}"),
                            "workspace_id": "w",
                            "request_id": format!("{prefix}{index:03}")
                        }
                    })
                })
                .collect(),
        );
        let reply = ipc_batch(&daemon.state_dir(), &requests);
        assert_eq!(reply["id"], Value::Null, "{reply}");
        assert_eq!(reply["error"]["code"], json!(-32002), "{reply}");
        assert_eq!(
            reply["error"]["message"],
            json!("BUDGET_EXCEEDED"),
            "{reply}"
        );
    }
    let listed = ipc_rpc(
        &daemon.state_dir(),
        &json!({"jsonrpc":"2.0","id":"list","method":"sessions/list","params":{}}),
    );
    let sessions = listed["result"]["structured"]["sessions"]
        .as_array()
        .unwrap();
    assert!(
        sessions.is_empty(),
        "oversized batch mutated state: {listed}"
    );
}

#[test]
fn standalone_snapshot_reserves_an_addressable_reply_before_dispatch() {
    let mut daemon = WcpDaemon::new("ls-wcp-standalone-budget");
    let state = daemon.state_dir();
    support::private_dir(&state);
    let snapshot =
        |len| json!({"jsonrpc": "2.0", "method": "state/snapshot", "id": "x".repeat(len)});
    let stopped = |request: &Value| -> Value {
        let mut child = spawn_wcp(&state);
        writeln!(child.child().stdin.take().unwrap(), "{request}").unwrap();
        let out = child.wait_with_output();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let fits = snapshot(65_275);
    let reply = stopped(&fits);
    assert_eq!(reply["error"]["code"], -32603);
    assert!(reply["id"] == fits["id"]);
    let first_over = snapshot(65_276);
    let reported = snapshot(65_400);
    for request in [&reported, &first_over] {
        let refusal = stopped(request);
        assert_eq!(refusal["error"]["code"], -32002);
        assert_eq!(refusal.get("id"), Some(&Value::Null));
    }
    daemon.start(&[]);
    let refusal = ipc_rpc(&state, &first_over);
    assert_eq!(refusal["error"]["code"], -32002);
    assert_eq!(refusal.get("id"), Some(&Value::Null));
}

#[test]
fn stdio_batch_transport_errors_keep_every_accepted_id_and_budget_oversized_batches() {
    let root = support::scratch_dir("ls-wcp-stdio-batch");
    let state = root.join("state");
    support::private_dir(&state);
    let make_snapshots = |count: usize| -> Value {
        Value::Array(
            (0..count)
                .map(|index| {
                    json!({
                        "jsonrpc": "2.0",
                        "id": index,
                        "method": "state/snapshot",
                        "params": {}
                    })
                })
                .collect(),
        )
    };

    let mut stopped_over = spawn_wcp(&state);
    let batch_400 = make_snapshots(400);
    {
        let mut stdin = stopped_over.child().stdin.take().unwrap();
        writeln!(stdin, "{batch_400}").unwrap();
        stdin.flush().unwrap();
    }
    let out_over = stopped_over.wait_with_output();
    assert!(out_over.status.success());
    let over_reply: Value =
        serde_json::from_str(String::from_utf8(out_over.stdout).unwrap().trim()).unwrap();
    assert_eq!(over_reply["id"], Value::Null, "{over_reply}");
    assert_eq!(over_reply["error"]["code"], json!(-32002), "{over_reply}");
    assert_eq!(
        over_reply["error"]["message"],
        json!("BUDGET_EXCEEDED"),
        "{over_reply}"
    );

    let mut stopped_fit = spawn_wcp(&state);
    let batch_250 = make_snapshots(250);
    {
        let mut stdin = stopped_fit.child().stdin.take().unwrap();
        writeln!(stdin, "{batch_250}").unwrap();
        stdin.flush().unwrap();
    }
    let out_fit = stopped_fit.wait_with_output();
    assert!(out_fit.status.success());
    assert!(out_fit.stdout.len() <= langspan::protocol::MAX_FRAME_BYTES);
    let fit_reply: Value =
        serde_json::from_str(String::from_utf8(out_fit.stdout).unwrap().trim()).unwrap();
    let fit_items = fit_reply
        .as_array()
        .unwrap_or_else(|| panic!("expected array: {fit_reply}"));
    assert_eq!(fit_items.len(), 250, "{fit_reply}");
    for (index, item) in fit_items.iter().enumerate() {
        assert_eq!(item["id"], json!(index), "{item}");
        assert_eq!(item["error"]["code"], json!(-32603), "{item}");
    }

    let listener = UnixListener::bind(state.join("daemon.sock")).unwrap();
    fs::set_permissions(state.join("daemon.sock"), fs::Permissions::from_mode(0o600)).unwrap();
    let server = std::thread::spawn(move || {
        let (sock, _) = listener.accept().unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut line = String::new();
        let _ = BufReader::new(sock).read_line(&mut line);
        line
    });
    let mut lost_child = spawn_wcp(&state);
    {
        let mut stdin = lost_child.child().stdin.take().unwrap();
        writeln!(stdin, "{batch_250}").unwrap();
        stdin.flush().unwrap();
    }
    let out_lost = lost_child.wait_with_output();
    assert!(out_lost.status.success());
    assert!(out_lost.stdout.len() <= langspan::protocol::MAX_FRAME_BYTES);
    let lost_reply: Value =
        serde_json::from_str(String::from_utf8(out_lost.stdout).unwrap().trim()).unwrap();
    let lost_items = lost_reply
        .as_array()
        .unwrap_or_else(|| panic!("expected array: {lost_reply}"));
    assert_eq!(lost_items.len(), 250, "{lost_reply}");
    for (index, item) in lost_items.iter().enumerate() {
        assert_eq!(item["id"], json!(index), "{item}");
        assert_eq!(item["error"]["code"], json!(-32603), "{item}");
    }
    assert!(!server.join().unwrap().is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn piped_stdio_replies_invalid_request_to_idless_invalid_object() {
    let mut daemon = WcpDaemon::new("ls-wcp-idless");
    daemon.start(&[]);
    for bad in [
        r#"{"jsonrpc":"2.0"}"#,
        r#"{"jsonrpc":"1.0","method":"sessions/list"}"#,
    ] {
        let mut child = spawn_wcp(&daemon.state_dir());
        {
            let mut stdin = child.child().stdin.take().unwrap();
            writeln!(stdin, "{bad}").unwrap();
            stdin.flush().unwrap();
        }
        let output = child.wait_with_output();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 1, "input {bad} gave stdout `{stdout}`");
        let reply: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(reply["id"], Value::Null, "{reply}");
        assert_eq!(reply["error"]["code"], json!(-32600), "{reply}");
        assert_eq!(
            reply["error"]["message"],
            json!("INVALID_REQUEST"),
            "{reply}"
        );
    }
}

fn ipc_batch(state_dir: &Path, request: &Value) -> Value {
    let mut stream = UnixStream::connect(state_dir.join("daemon.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    writeln!(stream, "{request}").unwrap();
    stream.flush().unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    assert!(
        line.len() <= langspan::protocol::MAX_FRAME_BYTES,
        "{}",
        line.len()
    );
    serde_json::from_str(line.trim()).unwrap_or_else(|error| panic!("{error}: {line}"))
}

fn register_workspace(daemon: &WcpDaemon) {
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
}

fn record_check(
    daemon: &WcpDaemon,
    request_id: &str,
    tree_oid: &str,
    name: &str,
    result: CheckResult,
) {
    assert!(matches!(
        daemon
            .call_legacy(
                request_id,
                Command::RecordCheck {
                    workspace_id: "w".into(),
                    name: name.into(),
                    command: "cargo test".into(),
                    tree_oid: tree_oid.into(),
                    head_oid: Some("b".repeat(40)),
                    inputs: Vec::new(),
                    result,
                    duration_ms: 10,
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
}

fn spawn_wcp(state: &Path) -> support::Owned {
    support::Owned::spawn(
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["wcp", "--state-dir"])
            .arg(state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
}

fn stdout_lines(child: &mut support::Owned) -> mpsc::Receiver<String> {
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
    rx
}

fn next_value(lines: &mpsc::Receiver<String>) -> Value {
    let line = lines.recv_timeout(Duration::from_secs(8)).unwrap();
    serde_json::from_str(line.trim()).unwrap_or_else(|error| panic!("{error}: {line}"))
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
