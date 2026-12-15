use super::Fixture;
use serde_json::{Value, json};
use std::{io::Write, os::unix::net::UnixStream, time::Duration};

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
