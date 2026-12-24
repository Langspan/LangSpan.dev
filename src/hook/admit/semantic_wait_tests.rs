use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const HOLDER: &str = "claude-code.alice";
const MODULE: &str = "src/core.rs";
const CALLER: &str = "src_status.rs";
const SYMBOL: &str = "Clock";

#[derive(Clone, Copy)]
enum Mode {
    ReleaseAfterPolls(u32),
    HandoffAfterPolls(u32),
    HoldForever,
    MutateCallerThenRelease(u32),
}

struct RecordedWait {
    holder: Option<String>,
    result: langspan_core::WaitResult,
}

struct ServerState {
    held: bool,
    polls: u32,
    admits: Vec<String>,
    waits: Vec<RecordedWait>,
    first_request: Option<String>,
}

struct MockCoordinator {
    base: PathBuf,
    state: PathBuf,
    work: PathBuf,
    sock: PathBuf,
    done: Arc<AtomicBool>,
    shared: Arc<Mutex<ServerState>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockCoordinator {
    fn start(wait_ms: u32, mode: Mode) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "ls-sem-wait-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let state = base.join("state");
        let work = base.join("work");
        fs::create_dir_all(&work).unwrap();
        crate::fs::local::private_directory(&state).unwrap();
        fs::write(work.join(CALLER), "pub fn run() {}\n").unwrap();
        let sock = state.join("daemon.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        fs::set_permissions(&sock, fs::Permissions::from_mode(0o600)).unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&done);
        let shared = Arc::new(Mutex::new(ServerState {
            held: true,
            polls: 0,
            admits: Vec::new(),
            waits: Vec::new(),
            first_request: None,
        }));
        let state_ref = Arc::clone(&shared);
        let work_path = work.clone();
        let handle = std::thread::spawn(move || {
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else { break };
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let mut line = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let req: Request = serde_json::from_str(&line).unwrap();
                let mut lease_valid = None;
                let mut replayed = false;
                let outcome = match &req.command {
                    Command::WorkspaceRegister { workspace_id, root } => Outcome::Workspace {
                        workspace: langspan_core::Workspace {
                            workspace_id: workspace_id.clone(),
                            root: root.clone(),
                            verified_overlaps: Vec::new(),
                        },
                    },
                    Command::SessionRegister {
                        session_id,
                        workspace_id,
                        ..
                    } => Outcome::Session {
                        session: langspan_core::Session {
                            session_id: session_id.clone(),
                            last_contact_wall_ms: 0,
                            contact_origin_ms: None,
                            workspace_id: workspace_id.clone(),
                            generation: 1,
                            parent: None,
                            headless: false,
                        },
                    },
                    Command::SetPresence {
                        session_id,
                        shown,
                        window_ms,
                    } => Outcome::Presence {
                        session_id: session_id.clone(),
                        setting: langspan_core::PresenceSetting {
                            shown: *shown,
                            window_ms: *window_ms,
                        },
                    },
                    Command::ObserveSessionLiveness {
                        session_id,
                        process,
                        status,
                    } => Outcome::SessionLiveness {
                        liveness: langspan_core::SessionLiveness {
                            session_id: session_id.clone(),
                            process: process.clone(),
                            status: *status,
                            observed_at_ms: 1,
                            generation: 1,
                        },
                    },
                    Command::Decisions { .. } => Outcome::Decisions {
                        decisions: Vec::new(),
                    },
                    Command::Policy { workspace_id } => Outcome::Policy {
                        workspace_id: workspace_id.clone(),
                        rows: vec![langspan_core::PolicyRow {
                            case: langspan_core::PolicyCase::Conflict,
                            policy: if wait_ms > 0 {
                                langspan_core::Policy::Wait
                            } else {
                                langspan_core::Policy::Refuse
                            },
                            configurable: true,
                            wait_ms,
                        }],
                    },
                    Command::AdmitTool {
                        session_id,
                        paths,
                        operation,
                        ..
                    } => {
                        let mut guard = state_ref.lock().unwrap();
                        guard.admits.push(req.request_id.clone());
                        if guard.first_request.as_deref() == Some(req.request_id.as_str()) {
                            replayed = true;
                            semantic_outcome()
                        } else if guard.held {
                            if guard.first_request.is_none() {
                                guard.first_request = Some(req.request_id.clone());
                            }
                            semantic_outcome()
                        } else {
                            lease_valid = Some(true);
                            Outcome::Admitted {
                                lease: langspan_core::Lease {
                                    lease_id: req.request_id.clone(),
                                    session_id: session_id.clone(),
                                    workspace_id: "ws".into(),
                                    paths: paths.clone(),
                                    generation: 1,
                                    expires_at_ms: 60_000,
                                    status: langspan_core::LeaseStatus::Active,
                                    operation: Some(operation.clone()),
                                    base_unknown: Vec::new(),
                                    regions: Vec::new(),
                                    renamed_to: Vec::new(),
                                    rebased: Vec::new(),
                                    exclusive_files: false,
                                },
                            }
                        }
                    }
                    Command::Holders { .. } => {
                        let mut guard = state_ref.lock().unwrap();
                        guard.polls += 1;
                        match mode {
                            Mode::ReleaseAfterPolls(n) | Mode::HandoffAfterPolls(n)
                                if guard.polls >= n =>
                            {
                                guard.held = false;
                            }
                            Mode::MutateCallerThenRelease(n) if guard.polls >= n => {
                                fs::write(work_path.join(CALLER), "pub fn run() { let _ = 1; }\n")
                                    .unwrap();
                                guard.held = false;
                            }
                            _ => {}
                        }
                        let holders = if guard.held {
                            vec![Conflict {
                                exclusive_files: false,
                                lease_id: "alice-lease".into(),
                                session_id: HOLDER.into(),
                                paths: vec![MODULE.into()],
                                regions: Vec::new(),
                            }]
                        } else {
                            Vec::new()
                        };
                        Outcome::Holders { holders }
                    }
                    Command::RecordWait {
                        session_id,
                        holder_session_id,
                        result,
                        ..
                    } => {
                        state_ref.lock().unwrap().waits.push(RecordedWait {
                            holder: holder_session_id.clone(),
                            result: *result,
                        });
                        Outcome::WaitRecorded {
                            session_id: session_id.clone(),
                        }
                    }
                    other => panic!("unexpected command in semantic wait test: {other:?}"),
                };
                let resp = Response {
                    version: req.version,
                    request_id: req.request_id,
                    replayed,
                    generation: 1,
                    lease_valid,
                    outcome,
                };
                let bytes = crate::protocol::encode(&resp).unwrap();
                let _ = stream.write_all(&bytes);
            }
        });
        Self {
            base,
            state,
            work,
            sock,
            done,
            shared,
            handle: Some(handle),
        }
    }

    fn config(&self) -> Config {
        Config {
            state_dir: self.state.clone(),
            workspace_id: "ws".into(),
            root: fs::canonicalize(&self.work).unwrap(),
            ttl_ms: 30_000,
            budget: Duration::from_secs(4),
            share_prompt: false,
            code_briefing: false,
            presence: false,
            presence_window_ms: langspan_core::PRESENCE_WINDOW_MS,
            outline_reads: false,
            usage: false,
            vendor: Vendor::ClaudeCode,
            user_level: false,
            native_grok: false,
            registered: false,
        }
    }

    fn run_bob(&self, tool_id: &str) -> (Identities, Reply) {
        let config = self.config();
        let ids = identities_for("claude-code", "bob", tool_id);
        let op = langspan_core::ToolIdentity {
            operation_id: ids.operation_id.clone(),
            source: "claude-code".into(),
            tool: "Edit".into(),
            input_digest: "a".repeat(64),
        };
        let mut session = Session::new(
            &config,
            Instant::now() + config.budget,
            "claude-code",
            None,
            true,
        );
        let reply = session.pre(
            &ids,
            &op,
            vec![CALLER.into()],
            (&[], &[]),
            false,
            BreakCheck::Off,
        );
        (ids, reply)
    }

    fn release(&self) {
        self.shared.lock().unwrap().held = false;
    }
}

impl Drop for MockCoordinator {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        let _ = std::os::unix::net::UnixStream::connect(&self.sock);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn semantic_outcome() -> Outcome {
    Outcome::SemanticConflict {
        semantic_status: None,
        holder_session_id: HOLDER.into(),
        symbol: SYMBOL.into(),
        edge: langspan_core::SemanticEdge {
            relation: "uses".into(),
            symbol: SYMBOL.into(),
            hops: 1,
        },
        requested_scope: CALLER.into(),
        holder_scope: MODULE.into(),
        retry_after_ms: 80,
        summary: format!(
            "{HOLDER} holds exported symbol {SYMBOL} in {MODULE}, which {CALLER} uses; retry after 80 ms or wait for release."
        ),
    }
}

#[test]
fn semantic_conflict_waits_and_resumes_immediately_on_release_and_handoff() {
    for mode in [Mode::ReleaseAfterPolls(2), Mode::HandoffAfterPolls(2)] {
        let mock = MockCoordinator::start(1_000, mode);
        let (ids, reply) = mock.run_bob("tool-wait");
        assert_eq!(reply.coverage, "admitted", "{reply:?}");
        assert!(reply.detail.contains("after waiting"), "{reply:?}");
        assert_eq!(
            super::wait::admission_of(&mock.state, &ids.operation_id, &ids.admit),
            crate::ids::admission_id(&ids.admit)
        );
        let guard = mock.shared.lock().unwrap();
        assert!(
            guard.polls >= 2,
            "expected Holders polling, got {}",
            guard.polls
        );
        assert_eq!(guard.waits.len(), 1);
        assert_eq!(guard.waits[0].holder.as_deref(), Some(HOLDER));
        assert_eq!(guard.waits[0].result, langspan_core::WaitResult::Admitted);
        drop(guard);

        let (_, replay) = mock.run_bob("tool-wait");
        assert_eq!(replay.coverage, "admitted", "{replay:?}");
    }
}

#[test]
fn semantic_conflict_refuses_immediately_under_refuse_policy_then_admits_after_release() {
    let mock = MockCoordinator::start(0, Mode::HoldForever);
    let (_, denied) = mock.run_bob("tool-refuse");
    assert_eq!(denied.coverage, "denied_semantic", "{denied:?}");
    assert_eq!(mock.shared.lock().unwrap().polls, 0);

    mock.release();
    let (_, admitted) = mock.run_bob("tool-after-release");
    assert_eq!(admitted.coverage, "admitted", "{admitted:?}");
}

#[test]
fn semantic_conflict_wait_timeout_returns_semantic_denial_and_keeps_refusal() {
    let mock = MockCoordinator::start(60, Mode::HoldForever);
    let (ids, reply) = mock.run_bob("tool-timeout");
    assert_eq!(reply.coverage, "denied_semantic", "{reply:?}");
    assert!(reply.detail.contains("after waiting"), "{reply:?}");
    let out: Value = serde_json::from_str(&reply.stdout).unwrap();
    let reason = out["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap();
    assert!(reason.contains("LangSpan semantic conflict"), "{reason}");
    assert!(reason.contains("waited"), "{reason}");
    assert!(reason.contains(SYMBOL), "{reason}");
    {
        let guard = mock.shared.lock().unwrap();
        assert!(guard.polls >= 1);
        assert_eq!(guard.waits.len(), 1);
        assert_eq!(guard.waits[0].holder.as_deref(), Some(HOLDER));
        assert_eq!(
            guard.waits[0].result,
            langspan_core::WaitResult::RefusedConflict
        );
    }
    let kept = super::wait::kept_refusal(&mock.state, &ids.operation_id)
        .expect("timed-out semantic refusal should be kept");
    assert_eq!(kept.coverage, "denied_semantic");
    let (_, second) = mock.run_bob("tool-timeout");
    assert_eq!(second.coverage, "denied_semantic", "{second:?}");
}

#[test]
fn semantic_conflict_wait_refuses_stale_when_caller_file_changes_while_waiting() {
    let mock = MockCoordinator::start(1_000, Mode::MutateCallerThenRelease(2));
    let (_, reply) = mock.run_bob("tool-stale");
    assert_eq!(reply.coverage, "denied_stale", "{reply:?}");
    let guard = mock.shared.lock().unwrap();
    assert_eq!(guard.waits.len(), 1);
    assert_eq!(guard.waits[0].holder.as_deref(), Some(HOLDER));
    assert_eq!(
        guard.waits[0].result,
        langspan_core::WaitResult::RefusedStale
    );
}
