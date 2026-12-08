//! The opt-in loopback WebSocket's boundary (issue #653): off by default,
//! never on another address, and a handshake refused unless its `Host`
//! names the listener, its `Origin` is listed and its token is one the
//! owner issued and has not revoked. Real TCP connections to a real
//! coordinator: the listener and its checks are what they verify.
#![cfg(unix)]

mod support;

#[path = "support/transports.rs"]
mod transports;

use serde_json::json;
use transports::{Coordinator, handshake, upgrade_headers};

#[test]
fn the_websocket_is_off_unless_the_owner_sets_it() {
    let coordinator = Coordinator::start(json!({}));
    assert_eq!(coordinator.websocket, None);
}

#[test]
fn a_websocket_address_off_loopback_keeps_the_coordinator_from_starting() {
    for address in ["0.0.0.0:0", "[::]:0"] {
        let refused = Coordinator::try_start(json!({"websocket":{"address":address}}));
        let stderr = refused.err().expect("the coordinator must not start");
        assert!(
            stderr.contains("not a loopback address"),
            "{address}: {stderr}"
        );
    }
}

/// What the owner reads from the real command: the token once, how to
/// offer it, and whether a revoke found one.
#[test]
fn the_token_command_shows_the_token_once_and_revoke_says_what_it_found() {
    let coordinator = Coordinator::start(json!({}));
    let run = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("websocket")
            .args(args)
            .arg("--state-dir")
            .arg(&coordinator.state)
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let (ok, issued, _) = run(&["token", "web"]);
    let token = issued
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("token for web: "))
        .unwrap_or_else(|| panic!("{issued}"));
    assert!(ok && token.len() == 64, "{issued}");
    assert!(
        issued.contains("subprotocol langspan.token.TOKEN beside langspan.v1"),
        "{issued}"
    );
    assert_eq!(run(&["revoke", "web"]).1, "revoked the token for web\n");
    assert_eq!(run(&["revoke", "web"]).1, "web had no token\n");
    let (ok, _, why) = run(&["token", "a b"]);
    assert!(!ok && why.contains("a client name has 1 to 64"), "{why}");
}

#[test]
fn a_handshake_is_refused_on_any_failed_check_and_a_revoked_token_stops_at_once() {
    let coordinator = Coordinator::start(
        json!({"websocket":{"address":"127.0.0.1:0","origins":["http://localhost:5173"]}}),
    );
    let address = coordinator.websocket.unwrap();
    let token = coordinator.token("web");
    let host = coordinator.host();
    let with = |name: &'static str, value: &str| {
        let mut headers = upgrade_headers(&host, &token);
        headers.retain(|(header, _)| *header != name);
        headers.push((name, value.to_owned()));
        headers
    };
    let accepted = upgrade_headers(&host, &token);
    assert_eq!(handshake(address, &accepted).0, 101);
    let mut browser = accepted.clone();
    browser.push(("Origin", "http://localhost:5173".into()));
    assert_eq!(handshake(address, &browser).0, 101);
    let port = address.port();
    for (headers, status) in [
        // DNS rebinding: a page on another name that resolves to loopback.
        (with("Host", &format!("evil.example:{port}")), 421),
        (with("Origin", "http://evil.example"), 403),
        (with("Sec-WebSocket-Protocol", "langspan.v1"), 401),
        (
            with("Sec-WebSocket-Protocol", "langspan.v1, langspan.token.0000"),
            401,
        ),
    ] {
        assert_eq!(handshake(address, &headers).0, status, "{headers:?}");
    }
    coordinator.websocket_command(&["revoke", "web"]);
    assert_eq!(handshake(address, &accepted).0, 401);
}
