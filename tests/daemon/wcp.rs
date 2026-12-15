use super::Fixture;
use serde_json::{Value, json};
use std::{io::Write, os::unix::net::UnixStream, time::Duration};

#[test]
fn stdio_negotiates_each_line_with_the_running_daemon() {
    use std::process::{Command, Stdio};
    let mut fixture = Fixture::new();
    fixture.start_with(&[("LANGSPAN_TEST_SEMANTIC_BLOCKING", "1")]);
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
        fixture.start_with(&[(
            "LANGSPAN_TEST_SEMANTIC_BLOCKING",
            if enabled { "1" } else { "0" },
        )]);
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
fn oversized_reply_returns_a_bounded_invalid_request_frame() {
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
    assert_eq!(reply["error"]["code"], -32600);
    assert_eq!(reply["error"]["message"], "INVALID_REQUEST");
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
