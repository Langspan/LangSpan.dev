//! Issue #1451: what ends when a subagent stops. Drives the stop hook
//! against a coordinator thread over a real store and real repositories.

use super::Scratch;
use crate::git::test_support::git;
use crate::hook::tool_call::subagent_session;
use crate::hook::{Config, claude_code, hosts_support, workspace::enter_session};
use crate::hook_workspace::resolve_workspace;
use crate::install::Vendor;
use crate::ipc::client::call_until;
use crate::protocol::{Request, Response};
use crate::store::Store;
use langspan_core::{Command, Outcome};
use proptest::prelude::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn config() -> ProptestConfig {
    hosts_support::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts_ended.txt"
        ),
        8,
    )
}

/// A coordinator on a state directory's socket that answers each request
/// from its store, until `finish` returns the store.
struct Coordinator {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    serving: JoinHandle<Store>,
}

impl Coordinator {
    fn start(state_dir: &Path) -> Self {
        crate::fs::local::private_directory(state_dir).unwrap();
        let mut store = Store::open(&state_dir.join("langspan.sqlite3")).unwrap();
        let socket = state_dir.join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let serving = std::thread::spawn(move || {
            let mut now = 1_000;
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                let mut stream = stream.unwrap();
                let mut line = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let request: Request = serde_json::from_str(&line).unwrap();
                now += 1;
                let command = &request.command;
                let done = store
                    .execute(&request.request_id, command, command, now)
                    .unwrap();
                let reply = Response {
                    version: request.version,
                    request_id: request.request_id,
                    replayed: done.replayed,
                    generation: done.generation,
                    lease_valid: done.lease_valid,
                    outcome: done.outcome,
                };
                let _caller_gone = writeln!(stream, "{}", serde_json::to_string(&reply).unwrap());
            }
            store
        });
        Self {
            socket,
            stop,
            serving,
        }
    }

    fn finish(self) -> Store {
        self.stop.store(true, Ordering::SeqCst);
        let _woken = UnixStream::connect(&self.socket);
        self.serving.join().unwrap()
    }
}

/// The parent session and its subagents, some of whose IDs start alike.
const AGENTS: [Option<&str>; 5] = [None, Some("a1"), Some("a12"), Some("w1"), Some("b")];

/// When a subagent stops, its session ends in every repository it worked
/// in, wherever it stops. Its parent's sessions and those of the other
/// subagents go on.
#[test]
fn a_finished_subagent_ends_in_every_repository_and_no_other_session_does() {
    let base = Scratch::new("r");
    let repositories = ["one", "two", "three"].map(|name| base.0.join(name));
    for root in &repositories {
        std::fs::create_dir_all(root).unwrap();
        git(root, &["init", "--quiet"]);
    }
    proptest!(config(), |(
        finished in 1_usize..5,
        its_own in prop::collection::vec(0_usize..3, 1..4),
        others in prop::collection::vec((0_usize..5, 0_usize..3), 0..5),
        stops_in in 0_usize..3,
    )| {
        let state = Scratch::new("e");
        let state_dir = state.0.join("s");
        let coordinator = Coordinator::start(&state_dir);
        let config = Config {
            user_level: true,
            ..Config::new(state_dir, "", PathBuf::new(), Vendor::ClaudeCode)
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut sessions = BTreeSet::new();
        let entered = its_own.iter().map(|at| (finished, *at)).chain(others);
        for (n, (agent, repository)) in entered.enumerate() {
            let placed = resolve_workspace(&config, repositories[repository].to_str(), deadline)
                .map_err(|reply| TestCaseError::fail(reply.detail))?;
            let own = match AGENTS[agent] {
                None => "alice".to_owned(),
                Some(id) => subagent_session("alice", id).unwrap(),
            };
            let (own, parent) = enter_session(&placed, "claude-code", own, None, deadline);
            let id = format!("claude-code.{own}");
            let register = Request::new(format!("register-{n}"), Command::SessionRegister {
                session_id: id.clone(),
                workspace_id: placed.workspace_id.clone(),
                parent,
                headless: false,
            });
            let reply = call_until(&config.state_dir, &register, deadline).unwrap();
            prop_assert!(matches!(reply.outcome, Outcome::Session { .. }), "{:?}", reply.outcome);
            sessions.insert((agent, id));
        }
        let event = json!({"hook_event_name": "SubagentStop", "session_id": "alice",
            "agent_id": AGENTS[finished], "cwd": repositories[stops_in]});
        let reply = claude_code::run_until(event.to_string().as_bytes(), &config, deadline);
        let store = coordinator.finish();
        for (agent, id) in &sessions {
            let state = store.state();
            prop_assert!(state.sessions().contains_key(id.as_str()), "{id} was not registered");
            let ended = state.activity().get(id.as_str()).is_some_and(|seen| seen.ended);
            prop_assert_eq!(ended, *agent == finished, "{}: {}", id, reply.detail);
        }
    });
}
