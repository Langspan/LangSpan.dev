// Unix only: the test writes to the Unix socket by hand.
#![cfg(unix)]

use super::*;
use std::io::Write;

/// ADR 0037, against this daemon on a real socket: it grants the
/// names it knows and says which only when it granted fewer than
/// were named, including to a request it could not read.
#[test]
fn the_daemon_names_what_it_granted_only_when_fewer_than_asked() {
    const CHILD: &str = "LANGSPAN_TEST_CAPABILITY_DAEMON";
    if let Some(state_dir) = std::env::var_os(CHILD) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _ = runtime.block_on(run(PathBuf::from(state_dir)));
        return;
    }
    struct Daemon(std::process::Child);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let directory = std::env::temp_dir().join(format!("ls-caps-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    let daemon = Daemon(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "daemon::unix::capability_tests::the_daemon_names_what_it_granted_only_when_fewer_than_asked",
            ])
            .env(CHILD, &directory)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = directory.join("daemon.sock");
    let started = Instant::now();
    while !socket.exists() {
        assert!(started.elapsed() < Duration::from_secs(20), "no socket");
        std::thread::sleep(Duration::from_millis(20));
    }
    let ask = |request: serde_json::Value| -> serde_json::Value {
        let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        writeln!(stream, "{request}").unwrap();
        serde_json::from_slice(&protocol::read_frame(stream).unwrap()).unwrap()
    };
    let all = protocol::Capabilities::ALL.names();
    let with = |command: serde_json::Value, names: &[String]| {
        serde_json::json!({"version": PROTOCOL_VERSION, "request_id": "caps",
            "command": command, "capabilities": names})
    };
    let version = serde_json::json!({"op": "version"});

    let reply = ask(with(version.clone(), &all));
    assert!(reply.get("capabilities").is_none(), "{reply}");
    let reply = ask(serde_json::json!({"version": PROTOCOL_VERSION,
        "request_id": "caps", "command": version}));
    assert!(reply.get("capabilities").is_none(), "{reply}");

    let mut later = all.clone();
    later.push("from_a_later_build".into());
    let reply = ask(with(version, &later));
    assert_eq!(reply["capabilities"], serde_json::json!(all), "{reply}");
    assert_eq!(reply["outcome"]["type"], "version", "{reply}");

    // A field of a capability this daemon lacks fails the request.
    let unread = serde_json::json!({"op": "version", "from_a_later_build": true});
    let fewer = &all[1..];
    let reply = ask(with(unread, fewer));
    assert_eq!(reply["outcome"]["code"], "invalid_request", "{reply}");
    assert!(reply.get("capabilities").is_none(), "{reply}");
    let reply = ask(serde_json::json!({"version": PROTOCOL_VERSION,
        "request_id": "caps", "command": {"op": "version", "x": 1},
        "capabilities": later}));
    assert_eq!(reply["outcome"]["code"], "invalid_request", "{reply}");
    assert_eq!(reply["capabilities"], serde_json::json!(all), "{reply}");
    // Without the request ID, as the client's fallback tests
    // answer (review comment 4715859499).
    assert_eq!(reply["request_id"], "", "{reply}");
    drop(daemon);
    fs::remove_dir_all(&directory).unwrap();
}
