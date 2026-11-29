#![cfg(windows)]
//! The coordinator and its clients over the named pipe on Windows (issue
//! #759): a real `langspan daemon` process, reached through
//! `langspan::client` on the operating system's pipe. A process and the OS
//! pipe are what this verifies, so it starts both for real. On Unix the same
//! calls use the socket, which the rest of the suite covers.

use langspan::{
    client::{self, ClientError},
    protocol::Request,
};
use langspan_core::{Command, Outcome};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::{Duration, Instant},
};

/// A folder of this test's own, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let path = std::env::temp_dir().join(format!("ls-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `langspan daemon` for `state`, which it creates owner-only.
fn start(state: &Path) -> Child {
    std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(state)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// What `daemon` wrote, once it has exited.
fn ended(daemon: &mut Child) -> String {
    daemon.wait().unwrap();
    let mut text = String::new();
    daemon
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

/// The coordinator's answer to a status request, within 30 s. A coordinator
/// that exits first fails the test with what it wrote.
fn status(daemon: &mut Child, state: &Path) -> Outcome {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match client::call(state, &Request::new("status", Command::Status)) {
            Ok(response) => return response.outcome,
            Err(error) => {
                if daemon.try_wait().unwrap().is_some() {
                    let said = ended(daemon);
                    panic!("the coordinator exited before it answered: {said}");
                }
                assert!(Instant::now() < deadline, "no answer within 30 s: {error}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

#[test]
fn a_client_reaches_the_coordinator_through_its_pipe_until_it_stops() {
    let scratch = Scratch::new("pipe");
    let state = scratch.0.join("state");
    let mut daemon = start(&state);
    assert!(
        matches!(status(&mut daemon, &state), Outcome::Status { .. }),
        "a status request is answered with the state"
    );
    let soon = Instant::now() + Duration::from_secs(5);
    assert!(client::accepts(&state, soon), "the pipe takes a connection");

    // A second coordinator for the same state directory does not start.
    let mut second = start(&state);
    let said = ended(&mut second);
    assert!(
        !second.wait().unwrap().success(),
        "a second coordinator exits with an error: {said}"
    );
    assert!(
        matches!(status(&mut daemon, &state), Outcome::Status { .. }),
        "the first still answers"
    );

    daemon.kill().unwrap();
    ended(&mut daemon);
    let request = Request::new("after", Command::Status);
    match client::call(&state, &request) {
        Err(ClientError::Unavailable(message)) => {
            assert!(message.contains(r"\\.\pipe\langspan-"), "{message}");
        }
        other => panic!("a stopped coordinator is unavailable, not {other:?}"),
    }
    let soon = Instant::now() + Duration::from_secs(1);
    assert!(!client::accepts(&state, soon), "nothing takes a connection");
}

#[test]
fn a_state_directory_others_can_reach_is_refused_before_connecting() {
    let scratch = Scratch::new("open");
    // Made by std::fs, so it inherits the temporary folder's ACL rather than
    // the owner-only one the coordinator would make.
    let state = scratch.0.join("state");
    std::fs::create_dir(&state).unwrap();
    match client::call(&state, &Request::new("open", Command::Status)) {
        Err(ClientError::Unavailable(message)) => {
            assert!(message.contains("owner-only"), "{message}");
        }
        other => panic!("an open state directory is refused, not {other:?}"),
    }
}
