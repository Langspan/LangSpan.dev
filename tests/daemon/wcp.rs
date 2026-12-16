use super::Fixture;
use langspan_core::wcp::{ErrorKind, Id, failure};
use serde_json::{Value, json};
use std::{io::Write, os::unix::net::UnixStream, time::Duration};

#[test]
fn stdio_negotiates_each_line_with_the_running_daemon() {
    use std::process::{Command, Stdio};
    let mut fixture = Fixture::new();
    fixture.start();
    let mut child = super::support::Owned::spawn(
        Command::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["wcp", "--state-dir"])
            .arg(fixture.state_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let input = child.child().stdin.as_mut().unwrap();
    writeln!(input, "{{").unwrap();
    let mut frame =
        json!({"method":"wcp/initialize","params":{"protocolVersion":"0.1"},"jsonrpc":"2.0"});
    writeln!(input, "{frame}").unwrap();
    frame["id"] = json!("stdio");
    writeln!(input, "{frame}").unwrap();
    let output = child.wait_with_output();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(
        replies[1],
        serde_json::from_slice::<Value>(&request(&fixture, frame)).unwrap()
    );
}

fn request(fixture: &Fixture, frame: Value) -> Vec<u8> {
    let mut socket = UnixStream::connect(fixture.state_dir().join("daemon.sock")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    writeln!(socket, "{frame}").unwrap();
    langspan::protocol::read_frame(socket).unwrap()
}

#[test]
fn initialize_reports_the_running_daemons_capabilities() {
    for enabled in [false, true] {
        let mut fixture = Fixture::new();
        if enabled {
            fixture.start();
        } else {
            fixture.start_with(&[("LANGSPAN_TEST_SEMANTIC_BLOCKING_OFF", "1")]);
        }
        let frame = json!({"jsonrpc":"2.0","method":"wcp/initialize","id":"client-1",
            "params":{"protocolVersion":"0.1"}});
        let reply: Value = serde_json::from_slice(&request(&fixture, frame)).unwrap();
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], "client-1");
        let result = &reply["result"];
        assert_eq!(result["door"], "two-way");
        let summary = result["summary"].as_str().unwrap();
        assert!(!summary.is_empty() && summary.len() <= 512);
        assert_eq!(result["structured"]["protocolVersion"], "0.1");
        let caps = &result["structured"]["capabilities"];
        assert_eq!(
            caps["leases"],
            json!({"file":"built","task":"planned","build":"planned"})
        );
        for name in ["gates", "handoffs", "events", "skills"] {
            assert_eq!(caps[name], "built", "{name}");
        }
        let conflicts = if enabled {
            json!({"semantic":{"maxHops":1,"mode":"block"}})
        } else {
            json!({})
        };
        assert_eq!(caps["conflicts"], conflicts);
    }
}

#[test]
fn oversized_reply_returns_a_bounded_budget_refusal() {
    let mut fixture = Fixture::new();
    fixture.start();
    let mut frame = json!({"jsonrpc":"2.0","method":"wcp/initialize","id":"",
        "params":{"protocolVersion":"0.1"}});
    let id_bytes = langspan::protocol::MAX_FRAME_BYTES - frame.to_string().len() - 1;
    frame["id"] = json!("a".repeat(id_bytes));
    let bytes = request(&fixture, frame);
    assert_eq!(bytes.last(), Some(&b'\n'));
    assert!(bytes.len() <= langspan::protocol::MAX_FRAME_BYTES);
    let reply: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reply["jsonrpc"], "2.0");
    assert_eq!(reply.get("id"), Some(&Value::Null));
    assert_eq!(reply["error"]["code"], -32002);
    assert_eq!(reply["error"]["message"], "BUDGET_EXCEEDED");
}

#[test]
fn unsupported_version_returns_the_supported_version() {
    let mut fixture = Fixture::new();
    fixture.start();
    let frame = json!({"jsonrpc":"2.0","method":"wcp/initialize","id":7,
        "params":{"protocolVersion":"99"}});
    let reply: Value = serde_json::from_slice(&request(&fixture, frame)).unwrap();
    assert_eq!(reply["id"], 7);
    assert_eq!(reply["error"]["code"], -32004);
    assert_eq!(reply["error"]["message"], "UNSUPPORTED_VERSION");
    assert_eq!(
        reply["error"]["data"]["structured"]["protocolVersion"],
        "0.1"
    );
}

#[test]
fn discovery_envelopes_distinguish_absent_and_null_ids_on_stdio_and_ipc() {
    use std::process::{Command, Stdio};
    let mut fixture = Fixture::new();
    fixture.start();

    let null_id = json!({
        "jsonrpc": "2.0",
        "id": null,
        "method": "wcp/initialize",
        "extra": true,
        "params": {"protocolVersion": "0.1", "extra": []}
    });
    let ipc_null: Value = serde_json::from_slice(&request(&fixture, null_id)).unwrap();
    assert_eq!(ipc_null["id"], Value::Null);
    assert!(ipc_null.get("error").is_none(), "{ipc_null}");
    assert_eq!(ipc_null["result"]["door"], "two-way");
    assert_eq!(ipc_null["result"]["structured"]["protocolVersion"], "0.1");

    let batch = json!([
        {
            "jsonrpc": "2.0",
            "method": "wcp/initialize",
            "extra": {"kept": true},
            "params": {"protocolVersion": "0.1"}
        },
        {
            "jsonrpc": "2.0",
            "id": "batch",
            "method": "wcp/initialize",
            "trace": 1,
            "params": {"protocolVersion": "0.1"}
        }
    ]);
    let ipc_batch: Value = serde_json::from_slice(&request(&fixture, batch)).unwrap();
    let items = ipc_batch.as_array().expect("batch reply");
    assert_eq!(items.len(), 1, "{ipc_batch}");
    assert_eq!(items[0]["id"], "batch");
    assert_eq!(items[0]["result"]["structured"]["protocolVersion"], "0.1");

    let mut child = super::support::Owned::spawn(
        Command::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["wcp", "--state-dir"])
            .arg(fixture.state_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let input = child.child().stdin.as_mut().unwrap();
    writeln!(input, "{{").unwrap();
    let note = json!({
        "jsonrpc": "2.0",
        "method": "wcp/initialize",
        "extra": true,
        "params": {"protocolVersion": "0.1"}
    });
    writeln!(input, "{note}").unwrap();
    let asked = json!({
        "jsonrpc": "2.0",
        "id": null,
        "method": "wcp/initialize",
        "extra": true,
        "params": {"protocolVersion": "0.1", "extra": []}
    });
    writeln!(input, "{asked}").unwrap();
    let output = child.wait_with_output();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert_eq!(
        replies[0],
        typed_discovery_error(&Value::Null, ErrorKind::Parse)
    );
    assert_eq!(replies[1]["id"], Value::Null);
    assert!(replies[1].get("error").is_none(), "{}", replies[1]);
    assert_eq!(replies[1]["result"]["structured"]["protocolVersion"], "0.1");
}

fn typed_discovery_error(id: &Value, kind: ErrorKind) -> Value {
    let wire_id = match id {
        Value::String(text) => Id::<serde_json::Number>::Text(text.clone()),
        Value::Number(number) => Id::Number(number.clone()),
        _ => Id::Null,
    };
    serde_json::to_value(failure(wire_id, kind)).unwrap()
}
