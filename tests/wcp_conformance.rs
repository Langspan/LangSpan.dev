#![cfg(unix)]

mod support;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

const MAX_FRAME_BYTES: usize = 65_536;
const API_SOURCE: &str = "pub struct Clock;\npub(crate) struct Local;\n";
const ALICE: &str = "claude-code.alice";
const BOB: &str = "codex.bob";

fn is_external_target() -> bool {
    std::env::var_os("WCP_CONFORMANCE_BIN").is_some()
}

fn target_bin() -> PathBuf {
    std::env::var_os("WCP_CONFORMANCE_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(support::langspan_executable)
}

fn parse_ndjson_frame(raw: &[u8], max_bytes: Option<usize>) -> Result<Value, String> {
    if raw.last() != Some(&b'\n') {
        return Err(format!(
            "unterminated NDJSON frame: {}",
            String::from_utf8_lossy(raw)
        ));
    }
    if let Some(limit) = max_bytes
        && raw.len() > limit
    {
        return Err(format!("NDJSON frame exceeds {limit} bytes: {}", raw.len()));
    }
    let body = &raw[..raw.len() - 1];
    if body.contains(&b'\n') {
        return Err("NDJSON frame contains embedded LF".into());
    }
    let value: Value = serde_json::from_slice(body).map_err(|e| {
        format!(
            "invalid NDJSON frame ({e}): {}",
            String::from_utf8_lossy(body)
        )
    })?;
    if !value.is_object() {
        return Err(format!("expected JSON object frame: {value}"));
    }
    Ok(value)
}

fn decode_ndjson(bytes: &[u8]) -> Result<Vec<Value>, String> {
    bytes
        .split_inclusive(|&b| b == b'\n')
        .map(|raw| parse_ndjson_frame(raw, Some(MAX_FRAME_BYTES)))
        .collect()
}

fn read_ndjson_frame(reader: &mut impl BufRead, max_bytes: Option<usize>) -> Result<Value, String> {
    let mut raw = Vec::new();
    let n = match max_bytes {
        Some(limit) => reader
            .take(limit as u64 + 1)
            .read_until(b'\n', &mut raw)
            .map_err(|e| e.to_string())?,
        None => reader
            .read_until(b'\n', &mut raw)
            .map_err(|e| e.to_string())?,
    };
    if n == 0 {
        return Err("unexpected EOF reading NDJSON frame".into());
    }
    parse_ndjson_frame(&raw, max_bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn init_frame(id: Value, ver: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"wcp/initialize","params":{"protocolVersion":ver}})
}

fn assert_dual_payload(val: &Value, ctx: &str) {
    assert_eq!(val["door"], "two-way", "{ctx}: {val}");
    assert!(val["structured"].is_object(), "{ctx}: {val}");
    let s = val["summary"]
        .as_str()
        .unwrap_or_else(|| panic!("{ctx}: {val}"));
    assert!(!s.is_empty() && s.len() <= 512, "{ctx}: {val}");
}

fn validate_rpc_error(reply: &Value, id: &Value, code: i64, msg: &str) -> Result<(), String> {
    if reply.get("jsonrpc") != Some(&json!("2.0")) {
        return Err(format!("expected jsonrpc 2.0: {reply}"));
    }
    if reply.get("id") != Some(id) {
        return Err(format!("expected id {id}: {reply}"));
    }
    if reply.get("result").is_some() {
        return Err(format!("error reply must omit result: {reply}"));
    }
    if reply["error"]["code"] != code {
        return Err(format!("expected error code {code}: {reply}"));
    }
    if reply["error"]["message"] != msg {
        return Err(format!("expected error message {msg}: {reply}"));
    }
    Ok(())
}

fn assert_rpc_error(reply: &Value, id: Value, code: i64, msg: &str) {
    validate_rpc_error(reply, &id, code, msg).unwrap();
    assert_dual_payload(&reply["error"]["data"], msg);
}

fn assert_capability_state(val: &Value, name: &str) {
    assert!(
        matches!(val.as_str(), Some("built" | "planned")),
        "invalid capability state for {name}: {val}"
    );
}

fn assert_initialize_reply<'a>(ipc: &'a Value, id: &str) -> &'a Value {
    assert_eq!(ipc.get("jsonrpc"), Some(&json!("2.0")), "{ipc}");
    assert_eq!(ipc.get("id"), Some(&json!(id)), "{ipc}");
    assert!(ipc.get("error").is_none(), "{ipc}");
    assert_dual_payload(&ipc["result"], "wcp/initialize");
    let st = &ipc["result"]["structured"];
    assert_eq!(st["protocolVersion"], "0.1", "{ipc}");
    let caps = &st["capabilities"];
    assert_eq!(caps["leases"]["file"], "built", "{caps}");
    for kind in ["task", "build"] {
        assert_capability_state(&caps["leases"][kind], kind);
    }
    for name in ["handoffs", "gates", "events", "skills"] {
        assert_capability_state(&caps[name], name);
    }
    assert!(caps["conflicts"].is_object(), "{caps}");
    if let Some(sem) = caps["conflicts"].get("semantic") {
        assert!(
            sem["maxHops"].as_u64().is_some_and(|n| n >= 1),
            "invalid semantic maxHops: {sem}"
        );
        assert!(
            sem["mode"].as_str().is_some_and(|m| !m.is_empty()),
            "invalid semantic mode: {sem}"
        );
    }
    caps
}

fn assert_reconciled(sum: &Value, ctx: &str) {
    let a = sum["active"].as_u64().expect("active");
    let w = sum["waiting"].as_u64().expect("waiting");
    let h = sum["needs_human"].as_u64().expect("needs_human");
    assert_eq!(a + w + h, sum["total"].as_u64().expect("total"), "{ctx}");
}

struct WcpHarness {
    root: PathBuf,
    daemon: Option<support::Owned>,
}

impl WcpHarness {
    fn new() -> Self {
        let root = support::scratch_dir("wcp-conf");
        fs::create_dir(root.join("workspace")).unwrap();
        Self { root, daemon: None }
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    fn ws(&self) -> PathBuf {
        self.root.join("workspace")
    }

    fn start(&mut self, env: &[(&str, &str)]) {
        let mut cmd = Command::new(target_bin());
        cmd.env("LANGSPAN_AUTOSTART", "off")
            .env_remove("LANGSPAN_TEST_SCAN_EVERY_MS")
            .env_remove("LANGSPAN_TEST_SEMANTIC_BLOCKING_OFF")
            .envs(env.iter().copied())
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(self.state()))
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        self.daemon = Some(support::Owned::spawn(&mut cmd));
        let probe = init_frame(json!("ready"), "0.1");
        support::wait_for(
            "daemon wcp/initialize",
            support::DAEMON_START_HANG,
            || match self.try_ipc(&probe) {
                Ok(r) if r["jsonrpc"] == "2.0" => Ok(()),
                Ok(r) => Err(format!("unexpected probe reply: {r}")),
                Err(err) => {
                    if let Some(st) = self.daemon.as_mut().unwrap().child().try_wait().unwrap() {
                        let out = self.daemon.take().unwrap().wait_with_output();
                        panic!(
                            "daemon exited: {st}: {}",
                            String::from_utf8_lossy(&out.stderr)
                        );
                    }
                    Err(err)
                }
            },
        );
    }

    fn try_ipc(&self, frame: &Value) -> Result<Value, String> {
        let sock = self.state().join("daemon.sock");
        let mut s = UnixStream::connect(sock).map_err(|e| e.to_string())?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        writeln!(s, "{frame}").map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(s);
        read_ndjson_frame(&mut reader, Some(MAX_FRAME_BYTES))
    }

    fn ipc(&self, frame: &Value) -> Value {
        self.try_ipc(frame).unwrap()
    }

    fn ipc_raw(&self, frame: &str) -> Vec<u8> {
        let mut s = UnixStream::connect(self.state().join("daemon.sock")).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(frame.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        BufReader::new(s)
            .take(MAX_FRAME_BYTES as u64 + 1)
            .read_until(b'\n', &mut bytes)
            .unwrap();
        bytes
    }

    fn stdio_wcp(&self, lines: &[String]) -> Vec<Value> {
        let mut cmd = Command::new(target_bin());
        cmd.env("LANGSPAN_AUTOSTART", "off")
            .args(["wcp", "--state-dir"])
            .arg(self.state())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = support::Owned::spawn(&mut cmd);
        let input = child.child().stdin.as_mut().unwrap();
        for line in lines {
            writeln!(input, "{line}").unwrap();
        }
        let out = child.wait_with_output();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        decode_ndjson(&out.stdout).unwrap()
    }

    fn cli(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(target_bin())
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(args)
            .output()
            .unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        (out.status.code().unwrap(), stdout, stderr)
    }

    fn json(&self, args: &[&str], expect: i32) -> Value {
        let full: Vec<&str> = args.iter().copied().chain(["--json"]).collect();
        let (code, stdout, stderr) = self.cli(&full);
        assert_eq!(code, expect, "{full:?}: {stdout}{stderr}");
        serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{full:?}: {e}\n{stdout}{stderr}"))
    }

    fn ok(&self, args: &[&str]) -> Value {
        self.json(args, 0)
    }

    fn err_code(&self, args: &[&str]) -> String {
        self.json(args, 1)["outcome"]["code"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn claim(&self, sess: &str, paths: &[&str], req: &str, expect: i32) -> Value {
        let mut args = vec![
            "claim",
            "--session",
            sess,
            "--ttl-ms",
            "60000",
            "--request-id",
            req,
        ];
        args.extend_from_slice(paths);
        self.json(&args, expect)
    }

    fn release(&self, sess: &str, path: &str) -> Value {
        self.ok(&["release", path, "--session", sess])
    }

    fn handoff(&self, sess: &str, text: &str, path: &str, req: &str) -> Value {
        self.ok(&["handoff", sess, text, path, "--request-id", req])
    }

    fn mcp(&self, method: &str, params: Value) -> Value {
        let mut cmd = Command::new(target_bin());
        cmd.env("LANGSPAN_AUTOSTART", "off")
            .args(["mcp", "--state-dir"])
            .arg(self.state())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = support::Owned::spawn(&mut cmd);
        let mut stdin = child.child().stdin.take().unwrap();
        let mut stdout = BufReader::new(child.child().stdout.take().unwrap());
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"wcp-conformance","version":"0.1.0"}}});
        writeln!(stdin, "{init}").unwrap();
        stdin.flush().unwrap();
        let init_reply = read_ndjson_frame(&mut stdout, None).unwrap();
        assert_eq!(init_reply.get("id"), Some(&json!(1)), "{init_reply}");
        let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        let call = json!({"jsonrpc":"2.0","id":2,"method":method,"params":params});
        writeln!(stdin, "{ready}\n{call}").unwrap();
        stdin.flush().unwrap();
        let reply =
            read_ndjson_frame(&mut stdout, None).unwrap_or_else(|e| panic!("{method}: {e}"));
        drop(stdin);
        let _ = child.wait_with_output();
        reply
    }

    fn hold_semantic_symbol(&self, req: &str, path: &str, sym: &str, kind: &str) {
        if let Some(cmd) = std::env::var_os("WCP_CONFORMANCE_SEMANTIC_HOLDER_CMD") {
            let out = Command::new(&cmd)
                .args([
                    "--state-dir",
                    self.state().to_str().unwrap(),
                    "--workspace",
                    self.ws().to_str().unwrap(),
                    "--session",
                    ALICE,
                    "--path",
                    path,
                    "--symbol",
                    sym,
                    "--kind",
                    kind,
                    "--request-id",
                    req,
                ])
                .env("WCP_CONFORMANCE_STATE_DIR", self.state())
                .env("WCP_CONFORMANCE_WORKSPACE", self.ws())
                .env("WCP_CONFORMANCE_BIN", target_bin())
                .output()
                .unwrap_or_else(|e| {
                    panic!("failed to run WCP_CONFORMANCE_SEMANTIC_HOLDER_CMD {cmd:?}: {e}")
                });
            assert!(
                out.status.success(),
                "WCP_CONFORMANCE_SEMANTIC_HOLDER_CMD failed: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        assert!(
            !is_external_target(),
            "external server advertises conflicts.semantic blocking; set WCP_CONFORMANCE_SEMANTIC_HOLDER_CMD to an executable accepting --state-dir --workspace --session --path --symbol --kind --request-id"
        );
        let digest = sha256_hex(API_SOURCE.as_bytes());
        let reply = self.ipc(&json!({
            "version":10,"request_id":req,"capabilities":["versioned_keys","semantic_status"],
            "command":{
                "op":"admit_tool","session_id":ALICE,"paths":[path],"ttl_ms":60000,
                "operation":{"operation_id":req,"source":"wcp-conformance","tool":"Edit","input_digest":digest},
                "base":[{"path":path,"state":{"type":"present","digest":digest,"kind":"regular"}}],
                "keys":[{"key":{"type":"symbol","path":path,"symbol":[sym]},"kind":kind,"base_version":0,"base_hash":digest,"observed_hash":digest}]
            }
        }));
        assert_eq!(reply["outcome"]["type"], "admitted", "{reply}");
    }

    fn mcp_admit(&self, sess: &str, path: &str, req: &str) -> Value {
        let args = json!({"request_id":req,"session_id":sess,"paths":[path],"ttl_ms":60000});
        self.mcp(
            "tools/call",
            json!({"name":"langspan_admit","arguments":args}),
        )
    }

    fn init_git(&self, files: &[(&str, &str)]) {
        let ws = self.ws();
        support::git_fixed_date(&ws, &["init", "-q"]);
        for (name, body) in files {
            fs::write(ws.join(name), body).unwrap();
        }
        let mut add = vec!["add"];
        add.extend(files.iter().map(|(name, _)| *name));
        support::git_fixed_date(&ws, &add);
        support::git_fixed_date(&ws, &["commit", "-qm", "seed"]);
    }

    fn setup(&self) {
        let ws = self.ws();
        self.ok(&[
            "workspace",
            "add",
            "w",
            ws.to_str().unwrap(),
            "--request-id",
            "ws",
        ]);
        for id in [ALICE, BOB] {
            self.ok(&["session", "start", id, "w", "--request-id", id]);
        }
    }
}

impl Drop for WcpHarness {
    fn drop(&mut self) {
        if let Some(mut d) = self.daemon.take() {
            d.stop();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn wcp_ndjson_framing_and_id_presence_reject_malformed_frames() {
    assert!(decode_ndjson(b"{\"a\":1} {\"b\":2}\n").is_err());
    assert!(decode_ndjson(b"{\"a\":1}").is_err());
    assert!(decode_ndjson(b"[1]\n").is_err());
    assert!(decode_ndjson(b"\n").is_err());
    let oversized = format!("{{\"p\":\"{}\"}}\n", "a".repeat(MAX_FRAME_BYTES));
    assert!(decode_ndjson(oversized.as_bytes()).is_err());
    let mut boundary = b"{}".to_vec();
    boundary.resize(MAX_FRAME_BYTES - 1, b' ');
    boundary.push(b'\n');
    assert_eq!(decode_ndjson(&boundary).unwrap(), vec![json!({})]);
    boundary.insert(2, b' ');
    assert!(decode_ndjson(&boundary).is_err());
    assert_eq!(
        decode_ndjson(b"{\"a\":1}\n{\"b\":2}\n").unwrap(),
        vec![json!({"a":1}), json!({"b":2})]
    );

    let missing_id = json!({"jsonrpc":"2.0","error":{"code":-32700,"message":"PARSE_ERROR"}});
    assert!(validate_rpc_error(&missing_id, &Value::Null, -32700, "PARSE_ERROR").is_err());
    let explicit_null =
        json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"PARSE_ERROR"}});
    assert!(validate_rpc_error(&explicit_null, &Value::Null, -32700, "PARSE_ERROR").is_ok());
}

#[test]
fn wcp_initialize_negotiates_version_capabilities_and_preserves_mcp_tools() {
    let mut base = WcpHarness::new();
    base.start(&[]);
    let req = init_frame(json!("init-1"), "0.1");
    let ipc = base.ipc(&req);
    assert_eq!(base.stdio_wcp(&[req.to_string()]), vec![ipc.clone()]);
    assert_initialize_reply(&ipc, "init-1");
    let tools = base.mcp("tools/list", json!({}));
    let list = tools["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = list.iter().filter_map(|t| t["name"].as_str()).collect();
    for tool in [
        "langspan_admit",
        "langspan_complete",
        "langspan_handoff",
        "langspan_status",
        "langspan_events",
        "langspan_integrate_check",
    ] {
        assert!(names.contains(&tool), "missing {tool}");
    }
    drop(base);

    if !is_external_target() {
        for blocking in [true, false] {
            let mut h = WcpHarness::new();
            if blocking {
                h.start(&[]);
            } else {
                h.start(&[("LANGSPAN_TEST_SEMANTIC_BLOCKING_OFF", "1")]);
            }
            let ipc = h.ipc(&req);
            assert_eq!(h.stdio_wcp(&[req.to_string()]), vec![ipc.clone()]);
            let caps = assert_initialize_reply(&ipc, "init-1");
            assert_eq!(
                caps["leases"],
                json!({"file":"built","task":"planned","build":"planned"})
            );
            for name in ["handoffs", "gates", "events", "skills"] {
                assert_eq!(caps[name], "built", "{name}");
            }
            let conflicts = if blocking {
                json!({"semantic":{"maxHops":1,"mode":"block"}})
            } else {
                json!({})
            };
            assert_eq!(caps["conflicts"], conflicts);
        }
    }
}

#[test]
fn wcp_error_codes_cover_jsonrpc_and_protocol_failures() {
    let mut h = WcpHarness::new();
    h.start(&[]);
    let replies = h.stdio_wcp(&[
        "{".into(),
        json!({"jsonrpc":"1.0","id":1,"method":"wcp/initialize"}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"wcp/unknown"}).to_string(),
        json!({"jsonrpc":"2.0","id":3,"method":"wcp/initialize","params":{}}).to_string(),
        init_frame(json!(4), "99").to_string(),
    ]);
    assert_eq!(replies.len(), 5, "{replies:?}");
    assert_rpc_error(&replies[0], Value::Null, -32700, "PARSE_ERROR");
    assert_rpc_error(&replies[1], Value::Null, -32600, "INVALID_REQUEST");
    assert_rpc_error(&replies[2], json!(2), -32601, "METHOD_NOT_FOUND");
    assert_rpc_error(&replies[3], json!(3), -32602, "INVALID_PARAMS");
    assert_rpc_error(&replies[4], json!(4), -32004, "UNSUPPORTED_VERSION");
    assert_eq!(
        replies[4]["error"]["data"]["structured"]["protocolVersion"],
        "0.1"
    );

    let small = init_frame(json!("frame-limit"), "0.1");
    let mut legal = small.to_string().into_bytes();
    legal.resize(MAX_FRAME_BYTES - 1, b' ');
    legal.push(b'\n');
    assert_eq!(legal.len(), MAX_FRAME_BYTES);
    let raw = h.ipc_raw(std::str::from_utf8(&legal).unwrap());
    let bounded = parse_ndjson_frame(&raw, Some(MAX_FRAME_BYTES)).unwrap();
    assert_initialize_reply(&bounded, "frame-limit");

    let mut over = small.to_string().into_bytes();
    over.resize(MAX_FRAME_BYTES, b' ');
    over.push(b'\n');
    assert_eq!(over.len(), MAX_FRAME_BYTES + 1);
    let raw = h.ipc_raw(std::str::from_utf8(&over).unwrap());
    let bounded = parse_ndjson_frame(&raw, Some(MAX_FRAME_BYTES)).unwrap();
    assert_eq!(bounded["outcome"]["type"], "error", "{bounded}");
    assert_eq!(bounded["outcome"]["code"], "invalid_frame", "{bounded}");
    assert_eq!(
        bounded["outcome"]["message"], "expected newline-terminated JSON <=64 KiB",
        "{bounded}"
    );
    assert_eq!(bounded["request_id"], "", "{bounded}");
    assert!(bounded.get("jsonrpc").is_none(), "{bounded}");

    let absent = WcpHarness::new();
    let down = absent.stdio_wcp(&[init_frame(json!("down"), "0.1").to_string()]);
    assert_rpc_error(&down[0], json!("down"), -32603, "INTERNAL_ERROR");

    h.setup();
    assert_eq!(
        h.err_code(&["session", "start", "s", "no-ws", "--request-id", "e1"]),
        "workspace_not_found"
    );
    assert_eq!(
        h.err_code(&["claim", "a.rs", "--session", "no-s", "--request-id", "e2"]),
        "session_not_found"
    );
    assert_eq!(
        h.err_code(&[
            "claim",
            "a.rs",
            "--session",
            ALICE,
            "--ttl-ms",
            "0",
            "--request-id",
            "e3"
        ]),
        "invalid_ttl"
    );
    assert_eq!(
        h.err_code(&["session", "start", "bad id!", "w", "--request-id", "e4"]),
        "invalid_id"
    );
    h.claim(ALICE, &["a.rs"], "dup", 0);
    assert_eq!(
        h.claim(ALICE, &["b.rs"], "dup", 1)["outcome"]["code"],
        "request_id_conflict"
    );
    assert_eq!(
        h.err_code(&["complete", ALICE, "no-lease", "--request-id", "e5"]),
        "lease_not_found"
    );
    assert_eq!(
        h.err_code(&["complete", BOB, "dup", "--request-id", "e6"]),
        "not_holder"
    );
    h.ok(&["complete", ALICE, "dup", "--request-id", "e7"]);
    assert_eq!(
        h.err_code(&["complete", ALICE, "dup", "--request-id", "e8"]),
        "lease_not_active"
    );
    let exp_args = [
        "claim",
        "exp.rs",
        "--session",
        ALICE,
        "--ttl-ms",
        "1",
        "--request-id",
        "exp",
        "--json",
    ];
    let (exp_code, exp_out, exp_err) = h.cli(&exp_args);
    let exp_val: Value = serde_json::from_str(&exp_out).unwrap();
    assert_eq!(exp_val["outcome"]["type"], "admitted");
    let expected_code = if exp_val["lease_valid"] == true { 0 } else { 3 };
    assert_eq!(
        exp_code, expected_code,
        "exit 0 while live, 3 if 1ms lease already expired: {exp_out}{exp_err}"
    );
    support::wait_until("1ms lease expires", Duration::from_secs(10), || {
        let (code, out, _) = h.cli(&exp_args);
        code == 3 && serde_json::from_str::<Value>(&out).is_ok_and(|v| v["lease_valid"] == false)
    });
    assert_eq!(
        h.err_code(&["complete", ALICE, "exp", "--request-id", "e9"]),
        "lease_expired"
    );
}

#[test]
fn wcp_sessions_register_attach_pid_list_and_show() {
    let mut h = WcpHarness::new();
    h.start(&[]);
    h.setup();
    let pid = std::process::id().to_string();
    let live = h.ok(&[
        "session",
        "attach-pid",
        ALICE,
        &pid,
        "--request-id",
        "pid-1",
    ]);
    assert_eq!(live["outcome"]["type"], "session_liveness");
    assert_eq!(
        live["outcome"]["liveness"]["process"]["pid"],
        std::process::id()
    );
    h.ok(&[
        "intent",
        "set",
        ALICE,
        "src/lib.rs",
        "--summary",
        "conformance",
        "--request-id",
        "i1",
    ]);
    let admitted = h.claim(ALICE, &["src/lib.rs"], "lease-1", 0);
    let list = h.ok(&["session", "list"]);
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        json!({"session_id":ALICE,"workspace_id":"w","harness":"claude-code","generation":"current","live_lease_count":1})
    );
    let show = h.ok(&["session", "show", ALICE]);
    assert_eq!(show["intent_summary"], "conformance");
    assert_eq!(
        show["leases"][0]["lease_id"],
        admitted["outcome"]["lease"]["lease_id"]
    );
    assert_eq!(show["leases"][0]["paths"], json!(["src/lib.rs"]));
    let (code, _, stderr) = h.cli(&["session", "show", "unknown-session"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("unknown-session"), "{stderr}");
}

#[test]
fn wcp_file_leases_enforce_mutual_exclusion_idempotency_and_release() {
    let mut h = WcpHarness::new();
    if is_external_target() {
        h.start(&[]);
    } else {
        h.start(&[("LANGSPAN_TEST_INDEX_FILES_PER_PASS", "0")]);
    }
    fs::write(h.ws().join("lib.rs"), "pub fn f() {}\n").unwrap();
    h.setup();
    let granted = h.claim(ALICE, &["lib.rs"], "c1", 0);
    assert_eq!(granted["replayed"], false);
    assert_eq!(granted["lease_valid"], true);
    assert_eq!(granted["outcome"]["type"], "admitted");
    let replay = h.claim(ALICE, &["lib.rs"], "c1", 0);
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["outcome"], granted["outcome"]);

    let conflict = h.claim(BOB, &["lib.rs", "free.rs"], "cf1", 2);
    assert_eq!(conflict["outcome"]["type"], "conflict");
    if !is_external_target() {
        assert_eq!(conflict["outcome"]["semantic_status"], "cold");
    } else if let Some(status) = conflict["outcome"].get("semantic_status") {
        assert!(status.is_string(), "{conflict}");
    }
    assert_eq!(conflict["outcome"]["holders"][0]["session_id"], ALICE);
    assert_eq!(
        conflict["outcome"]["holders"][0]["paths"],
        json!(["lib.rs"])
    );
    let hint = conflict["outcome"]["retry_after_ms"].as_u64().unwrap();
    assert!((1..=2000).contains(&hint), "{conflict}");

    let mcp = h.mcp_admit(BOB, "lib.rs", "mcp-cf1");
    let sc = &mcp["result"]["structuredContent"]["outcome"];
    assert_eq!(sc["type"], "conflict", "{mcp}");
    assert!((1..=2000).contains(&sc["retry_after_ms"].as_u64().unwrap()));

    assert_eq!(
        h.claim(ALICE, &["free.rs"], "fr1", 0)["outcome"]["type"],
        "admitted"
    );
    let shared = h.json(
        &[
            "claim",
            "lib.rs",
            "--session",
            BOB,
            "--shared",
            "--request-id",
            "sh",
        ],
        2,
    );
    assert!(shared["message"].as_str().unwrap().contains("exclusive"));
    assert_eq!(h.release(ALICE, "lib.rs")["released"][0]["lease_id"], "c1");
    assert_eq!(
        h.claim(BOB, &["lib.rs"], "bob1", 0)["outcome"]["type"],
        "admitted"
    );
    assert_eq!(h.cli(&["release", "lib.rs", "--session", ALICE]).0, 1);
}

#[test]
fn wcp_semantic_conflict_blocks_1hop_importer_and_maps_to_32005() {
    let mut h = WcpHarness::new();
    h.init_git(&[
        ("api.rs", API_SOURCE),
        ("lib.rs", "mod api; mod caller;\n"),
        (
            "caller.rs",
            "use crate::api::{Clock, Local};\nfn run(_: Clock, _: Local) {}\n",
        ),
    ]);
    if is_external_target() {
        h.start(&[]);
    } else {
        h.start(&[("LANGSPAN_TEST_SCAN_EVERY_MS", "40")]);
    }
    let init = h.ipc(&init_frame(json!("cap"), "0.1"));
    let caps = assert_initialize_reply(&init, "cap");
    let semantic = &caps["conflicts"]["semantic"];
    if !is_external_target() {
        assert_eq!(semantic, &json!({"maxHops":1,"mode":"block"}));
    } else if semantic["mode"] != "block" {
        return;
    }
    h.setup();
    support::wait_until("warm semantic index", Duration::from_secs(20), || {
        let st = &h.ok(&["status"])["outcome"]["summary"]["semantic_status"]["w"];
        if is_external_target() && st.is_null() {
            return true;
        }
        st == "warm"
    });

    for (req, sym, kind) in [
        ("priv", "Local", "signature_change"),
        ("body", "Clock", "body_edit"),
    ] {
        h.hold_semantic_symbol(req, "api.rs", sym, kind);
        assert_eq!(
            h.claim(BOB, &["caller.rs"], &format!("ok-{req}"), 0)["outcome"]["type"],
            "admitted"
        );
        h.release(BOB, "caller.rs");
        h.release(ALICE, "api.rs");
    }

    h.hold_semantic_symbol("pub-sig", "api.rs", "Clock", "signature_change");
    let cli = h.claim(BOB, &["caller.rs"], "sem-cli", 2);
    let out = &cli["outcome"];
    assert_eq!(out["type"], "semantic_conflict");
    assert_eq!(out["holder_session_id"], ALICE);
    assert_eq!(out["symbol"], "Clock");
    assert_eq!(out["holderScope"], "api.rs");
    assert_eq!(out["requestedScope"], "caller.rs");
    assert_eq!(out["edge"]["hops"], 1);
    assert_eq!(out["semantic_status"], "warm");
    assert!((1..=2000).contains(&out["retry_after_ms"].as_u64().unwrap()));

    let mcp = h.mcp_admit(BOB, "caller.rs", "sem-mcp");
    assert_eq!(mcp.get("jsonrpc"), Some(&json!("2.0")), "{mcp}");
    assert_eq!(mcp.get("id"), Some(&json!(2)), "{mcp}");
    assert_eq!(mcp["error"]["code"], -32005, "{mcp}");
    assert_eq!(mcp["error"]["message"], "SEMANTIC_CONFLICT");
    let st = &mcp["error"]["data"]["structured"];
    assert_eq!(st["holder_session_id"], ALICE);
    assert_eq!(st["symbol"], "Clock");
    assert_eq!(st["holderScope"], "api.rs");
    assert_eq!(st["requestedScope"], "caller.rs");
    assert_eq!(st["semantic_status"], "warm");
    assert!(!mcp["error"]["data"]["summary"].as_str().unwrap().is_empty());

    h.handoff(ALICE, "Clock ready", "api.rs", "sem-ho");
    assert_eq!(
        h.claim(BOB, &["caller.rs"], "sem-ok", 0)["outcome"]["type"],
        "admitted"
    );
}

#[test]
fn wcp_handoffs_record_and_deliver_to_peer_session() {
    let mut h = WcpHarness::new();
    h.start(&[]);
    h.setup();
    let sent = h.handoff(ALICE, "Take over parser", "src/parser.rs", "ho-1");
    assert_eq!(sent["replayed"], false);
    assert_eq!(sent["outcome"]["type"], "message_sent");
    assert_eq!(sent["outcome"]["message"]["from"], ALICE);
    assert_eq!(sent["outcome"]["message"]["to"]["kind"], "next_session");
    assert_eq!(
        sent["outcome"]["message"]["paths"],
        json!(["src/parser.rs"])
    );
    let replay = h.handoff(ALICE, "Take over parser", "src/parser.rs", "ho-1");
    assert_eq!(replay["replayed"], true);
    let brief = h.ok(&["brief", BOB, "--request-id", "brief-1"]);
    let msgs = brief["outcome"]["briefing"]["messages"].as_array().unwrap();
    assert!(
        msgs.iter()
            .any(|m| m["message_id"] == "ho-1" && m["to"]["kind"] == "next_session")
    );
}

#[test]
fn wcp_gates_pin_receipts_to_commit_tree_oid() {
    let mut h = WcpHarness::new();
    h.init_git(&[("main.rs", "fn main() {}\n")]);
    h.start(&[]);
    h.setup();
    let ws = h.ws();
    let dir = ws.to_str().unwrap();
    let head = support::git_fixed_date(&ws, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let tree = support::git_fixed_date(&ws, &["rev-parse", "HEAD^{tree}"])
        .trim()
        .to_owned();
    let empty = h.ok(&["gate", "status", "--root", dir]);
    assert_eq!(
        empty,
        json!({"oid":head,"tree_oid":tree,"receipts":[],"verdict":"none"})
    );
    assert_eq!(
        h.cli(&["check", "run", "w", "--name", "smoke", "--", "true"])
            .0,
        0
    );
    let pass = h.ok(&["gate", "status", "HEAD", "--root", dir]);
    assert_eq!(pass["verdict"], "pass");
    assert_eq!(pass["receipts"][0]["name"], "smoke");
    assert_eq!(pass["receipts"][0]["result"], "pass");
    assert_eq!(
        h.cli(&["check", "run", "w", "--name", "lint", "--", "false"])
            .0,
        1
    );
    assert_eq!(
        h.ok(&["gate", "status", &head, "--root", dir])["verdict"],
        "fail"
    );

    fs::write(ws.join("next.rs"), "pub fn next() {}\n").unwrap();
    support::git_fixed_date(&ws, &["add", "next.rs"]);
    support::git_fixed_date(&ws, &["commit", "-qm", "second"]);
    let moved = h.ok(&["gate", "status", "HEAD", "--root", dir]);
    assert_eq!(moved["verdict"], "none");
    assert_eq!(moved["receipts"], json!([]));
    let pinned = h.ok(&["gate", "status", &head, "--root", dir]);
    assert_eq!(pinned["verdict"], "fail");
    assert_eq!(pinned["receipts"].as_array().unwrap().len(), 2);
    assert_eq!(
        h.cli(&["gate", "status", "nonexistent-oid", "--root", dir])
            .0,
        1
    );
}

#[test]
fn wcp_notifications_and_state_stream_reconcile_surfaces() {
    let mut h = WcpHarness::new();
    h.start(&[]);
    h.setup();
    let notify =
        json!({"jsonrpc":"2.0","method":"wcp/initialize","params":{"protocolVersion":"0.1"}});
    let replies = h.stdio_wcp(&[
        notify.to_string(),
        init_frame(json!("n1"), "0.1").to_string(),
    ]);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].get("id"), Some(&json!("n1")));

    let status = h.ok(&["status"]);
    assert_reconciled(&status["summary"], "status --json");
    let mut cmd = Command::new(target_bin());
    cmd.env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(h.state())
        .args(["watch", "--ndjson", "--max-lines", "3"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut watch = support::Owned::spawn(&mut cmd);
    let mut watch_out = BufReader::new(watch.child().stdout.take().unwrap());
    let snap = read_ndjson_frame(&mut watch_out, Some(MAX_FRAME_BYTES)).unwrap();
    assert_eq!(snap["type"], "snapshot");
    assert_eq!(snap["summary"], status["summary"]);
    assert_reconciled(&snap["summary"], "watch snapshot");

    h.claim(ALICE, &["src/lib.rs"], "w-lease", 0);
    h.handoff(ALICE, "Ready for review", "src/lib.rs", "w-ho");
    let e1 = read_ndjson_frame(&mut watch_out, Some(MAX_FRAME_BYTES)).unwrap();
    let e2 = read_ndjson_frame(&mut watch_out, Some(MAX_FRAME_BYTES)).unwrap();
    assert_eq!(e1["type"], "event");
    assert_eq!(e2["type"], "event");
    assert_eq!(e1["event_type"], "lease_granted");
    assert_eq!(e2["event_type"], "message_sent");
    assert!(e1["seq"].as_u64().unwrap() > snap["seq"].as_u64().unwrap());
    assert!(e2["seq"].as_u64().unwrap() > e1["seq"].as_u64().unwrap());
    assert_reconciled(&e1["summary"], "watch event 1");
    assert_reconciled(&e2["summary"], "watch event 2");
    assert!(watch.wait_with_output().status.success());

    let absent = WcpHarness::new();
    let (code, out, _) = absent.cli(&["watch", "--ndjson"]);
    assert_eq!(code, 1);
    assert_eq!(out, "{\"type\":\"unavailable\"}\n");
}
