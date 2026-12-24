#![cfg(unix)]

mod support;

use langspan::{ipc::client, protocol::Request};
use langspan_core::{Command, Outcome};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command as Process, Stdio},
    time::{Duration, Instant},
};

#[path = "daemon/semantic.rs"]
mod semantic;
#[path = "daemon/slow_reads.rs"]
mod slow_reads;
#[path = "daemon/wcp.rs"]
mod wcp;

struct Fixture {
    root: PathBuf,
    child: Option<support::Owned>,
}
impl Fixture {
    fn new() -> Self {
        let root = support::scratch_dir("ls-daemon");
        fs::create_dir(root.join("workspace")).unwrap();
        Self { root, child: None }
    }
    fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }
    fn start(&mut self) {
        self.start_with(&[]);
    }
    fn start_with(&mut self, env: &[(&str, &str)]) {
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
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        loop {
            if client::call(&self.state_dir(), &Request::new("ready", Command::Status)).is_ok() {
                break;
            }
            if let Some(status) = self.child.as_mut().unwrap().child().try_wait().unwrap() {
                let output = self.child.take().unwrap().wait_with_output();
                panic!(
                    "daemon exited before readiness: {status}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn call(&self, id: &str, command: Command) -> langspan::protocol::Response {
        client::call(&self.state_dir(), &Request::new(id, command)).unwrap()
    }
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            child.stop();
        }
    }
    fn setup(&self) {
        assert!(matches!(
            self.call(
                "workspace",
                Command::WorkspaceRegister {
                    workspace_id: "w".into(),
                    root: self.root.join("workspace").to_str().unwrap().into()
                }
            )
            .outcome,
            Outcome::Workspace { .. }
        ));
        for id in ["alice", "bob"] {
            assert!(matches!(
                self.call(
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
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn semantic_cold_literal_refusal() {
    let mut f = Fixture::new();
    f.start_with(&[("LANGSPAN_TEST_INDEX_FILES_PER_PASS", "0")]);
    std::fs::write(f.root.join("workspace/api.rs"), "pub struct Clock;").unwrap();
    f.setup();
    assert!(matches!(f.call("cold-status", Command::Status).outcome,
        Outcome::Status { summary: Some(summary), .. } if summary.semantic_status.get("w") == Some(&langspan_core::SemanticStatus::Cold)));
    let admit = |id: &str| Command::Admit {
        session_id: id.into(),
        paths: vec!["api.rs".into()],
        ttl_ms: 60_000,
    };
    assert_eq!(f.call("first", admit("alice")).lease_valid, Some(true));
    let conflict = f.call("second", admit("bob"));
    assert!(matches!(conflict.outcome, Outcome::Conflict { .. }));
    assert_eq!(
        serde_json::to_value(conflict.outcome).unwrap()["semantic_status"],
        "cold"
    );
}

#[test]
fn daemon_coordinates_two_sessions_and_recovers_original_grants() {
    let mut f = Fixture::new();
    f.start();
    f.setup();
    assert!(matches!(
        f.call(
            "intent",
            Command::IntentSet {
                ttl_ms: None,
                session_id: "alice".into(),
                paths: vec!["api.rs".into()],
                summary: "Change API".into()
            }
        )
        .outcome,
        Outcome::Intent { .. }
    ));
    let admission = Command::Admit {
        session_id: "alice".into(),
        paths: vec!["api.rs".into()],
        ttl_ms: 60_000,
    };
    let first = f.call("edit-a", admission.clone());
    assert_eq!(first.lease_valid, Some(true));
    let conflict = f.call(
        "edit-b",
        Command::Admit {
            session_id: "bob".into(),
            paths: vec!["api.rs".into(), "other.rs".into()],
            ttl_ms: 60_000,
        },
    );
    assert!(matches!(conflict.outcome, Outcome::Conflict { .. }));
    assert!(
        matches!(
            f.call(
                "edit-c",
                Command::Admit {
                    session_id: "bob".into(),
                    paths: vec!["other.rs".into()],
                    ttl_ms: 60_000
                }
            )
            .outcome,
            Outcome::Admitted { .. }
        ),
        "denied whole set must not hold its free member"
    );
    let retry = f.call("edit-a", admission.clone());
    assert!(retry.replayed);
    assert_eq!(retry.outcome, first.outcome);
    let generation = first.generation;
    f.stop();
    f.start();
    let retry = f.call("edit-a", admission);
    assert!(retry.replayed);
    assert_eq!(retry.outcome, first.outcome);
    assert_eq!(retry.lease_valid, Some(false));
    assert!(retry.generation > generation);
    assert!(matches!(
        f.call(
            "old-complete",
            Command::Complete {
                session_id: "alice".into(),
                lease_id: "edit-a".into()
            }
        )
        .outcome,
        Outcome::Error { .. }
    ));
}

#[test]
fn daemon_rejects_path_escape_and_unifies_symlink_aliases() {
    let mut f = Fixture::new();
    fs::write(f.root.join("workspace/real.rs"), "fn main() {}\n").unwrap();
    std::os::unix::fs::symlink("real.rs", f.root.join("workspace/alias.rs")).unwrap();
    std::os::unix::fs::symlink(&f.root, f.root.join("workspace/outside")).unwrap();
    f.start();
    f.setup();
    assert!(matches!(
        f.call(
            "alias",
            Command::Admit {
                session_id: "alice".into(),
                paths: vec!["alias.rs".into()],
                ttl_ms: 60_000
            }
        )
        .outcome,
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        f.call(
            "real",
            Command::Admit {
                session_id: "bob".into(),
                paths: vec!["real.rs".into()],
                ttl_ms: 60_000
            }
        )
        .outcome,
        Outcome::Conflict { .. }
    ));
    for (n, path) in ["../escape.rs", "outside/new.rs", "/absolute.rs"]
        .iter()
        .enumerate()
    {
        assert!(matches!(
            f.call(
                &format!("escape-{n}"),
                Command::Admit {
                    session_id: "bob".into(),
                    paths: vec![(*path).into()],
                    ttl_ms: 1000
                }
            )
            .outcome,
            Outcome::Error { .. }
        ));
    }
}

/// Issue #205: a client that connects the moment `daemon.sock` appears finds
/// an owner-only socket that answers, never the security refusal.
#[test]
fn a_client_that_connects_as_soon_as_the_socket_appears_is_answered() {
    for _ in 0..20 {
        let f = Fixture::new();
        let socket = f.state_dir().join("daemon.sock");
        let mut daemon = support::Owned::spawn(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(f.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        // Spin without sleeping, so the first sight of the path is as early
        // as a racing client could get.
        let mode = loop {
            match fs::symlink_metadata(&socket) {
                Ok(metadata) => break metadata.permissions().mode(),
                Err(_) => {
                    assert!(Instant::now() < deadline, "daemon did not bind its socket");
                    assert!(
                        daemon.child().try_wait().unwrap().is_none(),
                        "daemon exited"
                    );
                }
            }
        };
        let answer = client::call(&f.state_dir(), &Request::new("first", Command::Status));
        daemon.stop();
        assert_eq!(mode & 0o077, 0, "socket first seen with mode {mode:o}");
        assert!(answer.is_ok(), "{:?}", answer.err());
    }
}

/// A start that stopped between binding and renaming leaves `daemon.bind`;
/// the next start replaces it.
#[test]
fn a_socket_left_by_an_interrupted_start_does_not_block_the_next() {
    let mut f = Fixture::new();
    fs::create_dir(f.state_dir()).unwrap();
    fs::set_permissions(f.state_dir(), fs::Permissions::from_mode(0o700)).unwrap();
    let leftover = f.state_dir().join("daemon.bind");
    drop(std::os::unix::net::UnixListener::bind(&leftover).unwrap());
    f.start();
    assert!(!leftover.exists(), "only daemon.sock remains");
    assert!(matches!(
        f.call("status", Command::Status).outcome,
        Outcome::Status { .. }
    ));
}

/// `daemon.bind` is replaced only when it is this user's socket, as
/// `daemon.sock` is.
#[test]
fn a_file_in_place_of_the_binding_socket_is_refused() {
    let f = Fixture::new();
    fs::create_dir(f.state_dir()).unwrap();
    fs::set_permissions(f.state_dir(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(f.state_dir().join("daemon.bind"), "kept").unwrap();
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(support::socket_fits(f.state_dir()))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("refusing to replace a non-socket or foreign daemon.bind"),
        "{stderr}"
    );
    assert_eq!(
        fs::read_to_string(f.state_dir().join("daemon.bind")).unwrap(),
        "kept"
    );
    assert!(!f.state_dir().join("daemon.sock").exists());
}

#[test]
fn second_daemon_cannot_replace_live_socket() {
    let mut f = Fixture::new();
    f.start();
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(support::socket_fits(f.state_dir()))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("another daemon"));
    assert!(matches!(
        f.call("still-live", Command::Status).outcome,
        Outcome::Status { .. }
    ));
    let mode = fs::metadata(f.state_dir()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    assert_eq!(
        fs::metadata(f.state_dir().join("daemon.sock"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(f.state_dir().join("state.sqlite3"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn parallel_clients_get_one_grant_for_the_same_file() {
    let mut f = Fixture::new();
    f.start();
    f.setup();
    let requests = (0..16)
        .map(|n| {
            let directory = f.state_dir();
            std::thread::spawn(move || {
                client::call(
                    &directory,
                    &Request::new(
                        format!("parallel-{n}"),
                        Command::Admit {
                            session_id: if n % 2 == 0 {
                                "alice".into()
                            } else {
                                "bob".into()
                            },
                            paths: vec!["shared.rs".into()],
                            ttl_ms: 60_000,
                        },
                    ),
                )
                .unwrap()
                .outcome
            })
        })
        .collect::<Vec<_>>();
    let outcomes = requests
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes
            .iter()
            .filter(|v| matches!(v, Outcome::Admitted { .. }))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|v| matches!(v, Outcome::Conflict { .. }))
            .count(),
        15
    );
}

#[test]
fn cli_uses_the_same_daemon_and_exposes_conflict_exit_codes() {
    let mut f = Fixture::new();
    f.start();
    f.setup();
    let cli = |args: &[&str]| {
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(f.state_dir())
            .arg("--json")
            .args(args)
            .output()
            .unwrap()
    };
    let grant = cli(&[
        "admit",
        "alice",
        "from-cli.rs",
        "--ttl-ms",
        "60000",
        "--request-id",
        "cli-a",
    ]);
    assert!(
        grant.status.success(),
        "{}",
        String::from_utf8_lossy(&grant.stderr)
    );
    let response: langspan::protocol::Response = serde_json::from_slice(&grant.stdout).unwrap();
    assert_eq!(response.lease_valid, Some(true));
    let conflict = cli(&["admit", "bob", "from-cli.rs", "--request-id", "cli-b"]);
    assert_eq!(conflict.status.code(), Some(2));
    let done = cli(&["complete", "alice", "cli-a", "--request-id", "cli-done"]);
    assert!(done.status.success());
    let retry = cli(&[
        "admit",
        "alice",
        "from-cli.rs",
        "--ttl-ms",
        "60000",
        "--request-id",
        "cli-a",
    ]);
    assert_eq!(
        retry.status.code(),
        Some(3),
        "a completed original grant must not exit successfully on replay"
    );
}

#[test]
fn malformed_frames_do_not_break_subsequent_requests() {
    use std::io::Write;
    let mut f = Fixture::new();
    f.start();
    for bytes in [b"{bad}\n".to_vec(), vec![b'a'; 65_537]] {
        let mut stream =
            std::os::unix::net::UnixStream::connect(f.state_dir().join("daemon.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(&bytes).unwrap();
        let reply = langspan::protocol::read_frame(stream).unwrap();
        let reply: langspan::protocol::Response = serde_json::from_slice(&reply).unwrap();
        assert!(matches!(reply.outcome, Outcome::Error { .. }));
    }
    assert!(matches!(
        f.call("after-bad-frame", Command::Status).outcome,
        Outcome::Status { .. }
    ));
}

/// Summaries of `limit - 12` to `limit` bytes holding several secrets, each
/// padded with two-byte characters so the cut redaction makes falls inside
/// one at some lengths and between two at others.
fn summaries_near(limit: usize) -> Vec<String> {
    let tail = " token=a password=b --token c --secret d";
    (limit - 12..=limit)
        .map(|len| {
            let lead = if (len - tail.len()).is_multiple_of(2) {
                ""
            } else {
                "a"
            };
            let pad = "é".repeat((len - lead.len() - tail.len()) / 2);
            let summary = format!("{lead}{pad}{tail}");
            assert_eq!(summary.len(), len, "fixture length");
            summary
        })
        .collect()
}

fn assert_bounded_redaction(summary: &str, original: &str, limit: usize) {
    assert!(summary.len() <= limit, "{} bytes: {summary}", summary.len());
    for secret in ["=a", "=b", "--token c", "--secret d"] {
        assert!(!summary.contains(secret), "{secret} kept: {summary}");
    }
    let kept = summary
        .strip_suffix("[redacted]")
        .unwrap_or_else(|| panic!("{summary}"));
    let before_secrets = kept.split(" token=").next().unwrap_or_default();
    assert!(original.starts_with(before_secrets), "{summary}");
}

#[test]
fn a_summary_near_its_limit_that_holds_secrets_is_stored_redacted_never_refused() {
    let mut f = Fixture::new();
    f.start();
    f.setup();
    let prompts = summaries_near(512);
    for (index, original) in prompts.iter().enumerate() {
        let command = Command::SessionPrompt {
            session_id: "alice".into(),
            summary: original.clone(),
            line_digests: Vec::new(),
        };
        let id = format!("prompt-{index}");
        let first = f.call(&id, command.clone());
        assert!(
            matches!(first.outcome, Outcome::SessionPrompted { .. }),
            "{} bytes: {:?}",
            original.len(),
            first.outcome
        );
        let retry = f.call(&id, command);
        assert!(retry.replayed, "{:?}", retry.outcome);
        assert_eq!(retry.outcome, first.outcome);
    }
    for (index, original) in summaries_near(2048).iter().enumerate() {
        let outcome = f
            .call(
                &format!("intent-{index}"),
                Command::IntentSet {
                    ttl_ms: None,
                    session_id: "bob".into(),
                    paths: vec!["api.rs".into()],
                    summary: original.clone(),
                },
            )
            .outcome;
        let Outcome::Intent { intent, .. } = outcome else {
            panic!("{} bytes: {outcome:?}", original.len())
        };
        assert_bounded_redaction(&intent.summary, original, 2048);
    }
    let Outcome::Events { events } = f
        .call(
            "read",
            Command::Events {
                after: 0,
                limit: 1000,
            },
        )
        .outcome
    else {
        panic!("events")
    };
    let stored: Vec<String> = events
        .into_iter()
        .filter_map(|recorded| match recorded.event {
            langspan_core::Event::SessionPrompted { summary, .. } => Some(summary),
            _ => None,
        })
        .collect();
    assert_eq!(stored.len(), prompts.len(), "{stored:?}");
    for (summary, original) in stored.iter().zip(&prompts) {
        assert_bounded_redaction(summary, original, 512);
    }
}

/// Rewrites one committed file every 50 ms for 3 s under a coordinator
/// started with `env`, and returns how many distinct versions of it the
/// coordinator's Git scans observed. A process test: what it verifies is the
/// coordinator's real scheduling of real Git scans (#455).
fn scans_seen_in_three_seconds(env: &[(&str, &str)]) -> usize {
    let mut f = Fixture::new();
    let workspace = f.root.join("workspace");
    let git = |args: &[&str]| {
        let status = Process::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&workspace)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}: {status}");
    };
    git(&["init", "-q"]);
    fs::write(workspace.join("tick.txt"), "0\n").unwrap();
    git(&["add", "tick.txt"]);
    git(&["commit", "-q", "-m", "start"]);
    f.start_with(env);
    f.setup();
    let until = Instant::now() + Duration::from_secs(3);
    let mut tick = 0u64;
    while Instant::now() < until {
        tick += 1;
        fs::write(workspace.join("tick.txt"), format!("{tick}\n")).unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
    let outcome = f
        .call(
            "read",
            Command::Events {
                after: 0,
                limit: 1000,
            },
        )
        .outcome;
    let Outcome::Events { events } = outcome else {
        panic!("events: {outcome:?}")
    };
    events
        .into_iter()
        .filter(|recorded| {
            matches!(&recorded.event, langspan_core::Event::DiskObserved { observation }
                if observation.path == "tick.txt")
        })
        .count()
}

/// Holds under any load: at the 2 s default, scans start at least 2 s apart,
/// so 3 s hold at most 3 of them, and load only makes them rarer. The
/// schedule at a shortened tick is a unit test in `src/daemon.rs`, since a
/// minimum number of scans in a fixed window depends on load (#469).
#[test]
fn without_the_test_setting_scans_are_at_least_two_seconds_apart() {
    let seen = scans_seen_in_three_seconds(&[]);
    assert!(
        seen <= 3,
        "{seen} scans saw the file change in 3 s at the 2 s tick"
    );
}

#[test]
fn a_no_op_registration_keeps_its_receipt_after_a_coordinator_crash() {
    let mut f = Fixture::new();
    f.start();
    let register = Command::WorkspaceRegister {
        workspace_id: "w".into(),
        root: f.root.join("workspace").to_str().unwrap().into(),
    };
    let created = f.call("create", register.clone());
    let repeated = f.call("repeat", register.clone());
    assert!(matches!(created.outcome, Outcome::Workspace { .. }));
    assert_eq!(repeated.outcome, created.outcome);
    assert!(!repeated.replayed);

    f.stop();
    f.start();
    let retry = f.call("repeat", register);
    assert!(retry.replayed);
    assert_eq!(retry.outcome, repeated.outcome);

    let other = Command::WorkspaceRegister {
        workspace_id: "other".into(),
        root: f.root.to_str().unwrap().into(),
    };
    assert!(matches!(f.call("repeat", other).outcome,
        Outcome::Error { code, .. } if code == "request_id_conflict"));
}

#[cfg(unix)]
fn short_root_in_tmp() -> std::path::PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    for seed in 0..64u32 {
        let name = format!(
            "{:04x}",
            (std::process::id() ^ seed.wrapping_mul(0x9e37)) & 0xffff
        );
        let path = std::path::Path::new("/tmp").join(name);
        if fs::DirBuilder::new().mode(0o700).create(&path).is_ok() {
            return fs::canonicalize(path).unwrap();
        }
    }
    panic!("no free 4-character directory in /tmp");
}

#[test]
#[cfg(unix)]
fn the_scratch_root_is_tmp_unless_given_an_existing_short_directory_directly_in_tmp() {
    let tmp = std::path::PathBuf::from("/tmp");
    let root = short_root_in_tmp();
    let long = support::scratch_dir_in(&tmp, "lsr");
    let nested = root.join("abcd");
    fs::create_dir(&nested).unwrap();
    let file = support::scratch_dir_in(&tmp, "lsf").join("f");
    fs::write(&file, "").unwrap();
    assert_eq!(support::scratch_root(None), tmp);
    for invalid in [
        std::path::PathBuf::new(),
        "relative".into(),
        "/tmp/zz-missing-root".into(),
        long.clone(),
        nested.clone(),
        file.clone(),
        root.join("..")
            .join(root.file_name().unwrap())
            .join("missing"),
    ] {
        assert_eq!(
            support::scratch_root(Some(invalid.as_os_str())),
            tmp,
            "{}",
            invalid.display()
        );
    }
    assert_eq!(support::scratch_root(Some(root.as_os_str())), root);
    let state = support::scratch_dir_in(&root, "lsk").join("state");
    let below_tmp = state.strip_prefix(fs::canonicalize(&tmp).unwrap()).unwrap();
    assert_eq!(
        support::socket_length_on_macos(&state),
        "/private/tmp/".len() + below_tmp.as_os_str().len() + "/daemon.sock".len()
    );
    support::socket_fits(&state);
    fs::remove_dir_all(&root).unwrap();
    fs::remove_dir_all(&long).unwrap();
    fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn the_socket_limit_in_support_is_the_coordinators() {
    let base = support::scratch_dir_in(std::path::Path::new("/tmp"), "lsk");
    let fill = support::SOCKET_PATH_MAX - base.as_os_str().len() - "//daemon.sock".len();
    for (name, starts) in [("a".repeat(fill), true), ("a".repeat(fill + 1), false)] {
        let state = base.join(&name);
        support::private_dir(&state);
        let socket = state.join("daemon.sock");
        let mut daemon = support::Owned::spawn(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(&state)
                .stdout(Stdio::null())
                .stderr(fs::File::create(base.join(format!("{starts}.err"))).unwrap()),
        );
        let status = Request::new("read", Command::Status);
        let answered = support::wait_for(
            &format!("{} to answer or exit", socket.display()),
            support::DAEMON_START_HANG,
            || match daemon.child().try_wait().unwrap() {
                Some(exit) => Ok(Err(exit)),
                None => client::call(&state, &status)
                    .map(|_| Ok(()))
                    .map_err(|error| error.to_string()),
            },
        );
        assert_eq!(
            answered.is_ok(),
            starts,
            "{} bytes: {answered:?}",
            socket.as_os_str().len()
        );
        daemon.stop();
        let stderr = fs::read_to_string(base.join(format!("{starts}.err"))).unwrap();
        assert_eq!(
            !stderr.contains("too long for a Unix socket"),
            starts,
            "{stderr}"
        );
    }
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn the_socket_check_flags_a_name_too_long_for_macos() {
    let state = std::env::temp_dir()
        .join("ls-some-long-name-12345-10")
        .join("state");
    assert_eq!(support::socket_length_on_macos(&state), 101);
    assert!(std::panic::catch_unwind(|| support::socket_fits(&state)).is_err());
    let state = std::env::temp_dir()
        .join("ls-some-long-name-1234-10")
        .join("state");
    assert_eq!(support::socket_length_on_macos(&state), 100);
    support::socket_fits(&state);
}

#[test]
fn the_socket_check_requires_scratch_dir_under_tmp() {
    let managed = support::scratch_dir("lssc");
    let state = managed.join("state");
    assert_eq!(
        support::socket_length_on_macos(&state),
        "/private/tmp/".len()
            + managed
                .strip_prefix(fs::canonicalize("/tmp").unwrap())
                .unwrap()
                .as_os_str()
                .len()
            + "/state/daemon.sock".len()
    );
    support::socket_fits(&state);
    fs::remove_dir_all(&managed).unwrap();

    let raw = std::path::PathBuf::from("/tmp/ls-unmanaged-tmp-check/state");
    let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
    if fs::canonicalize("/tmp").ok().as_ref() != Some(&temp) {
        let err = std::panic::catch_unwind(|| support::socket_fits(&raw)).unwrap_err();
        let message = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| err.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        assert!(
            message.contains("test state under /tmp must come from support::scratch_dir"),
            "{message}"
        );
    }
}
