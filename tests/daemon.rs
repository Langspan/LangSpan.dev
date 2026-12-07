#![cfg(unix)]

mod support;

use langspan::{ipc::client, protocol::Request};
use langspan_core::{Command, Outcome};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

#[path = "daemon/slow_reads.rs"]
mod slow_reads;

struct Fixture {
    root: PathBuf,
    child: Option<Child>,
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
        self.child = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .env_remove("LANGSPAN_TEST_SCAN_EVERY_MS")
                .envs(env.iter().copied())
                .args(["daemon", "--state-dir"])
                .arg(self.state_dir())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if client::call(&self.state_dir(), &Request::new("ready", Command::Status)).is_ok() {
                break;
            }
            if let Some(status) = self.child.as_mut().unwrap().try_wait().unwrap() {
                let output = self.child.take().unwrap().wait_with_output().unwrap();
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
            let _ = child.kill();
            let _ = child.wait();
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
fn daemon_coordinates_two_sessions_and_recovers_original_grants() {
    let mut f = Fixture::new();
    f.start();
    f.setup();
    assert!(matches!(
        f.call(
            "intent",
            Command::IntentSet {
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
        let mut f = Fixture::new();
        let socket = f.state_dir().join("daemon.sock");
        // Owned by the fixture at once, so a failed assertion below still
        // stops it (issue #239).
        let child = f.child.insert(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(f.state_dir())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        // Spin without sleeping, so the first sight of the path is as early
        // as a racing client could get.
        let mode = loop {
            match fs::symlink_metadata(&socket) {
                Ok(metadata) => break metadata.permissions().mode(),
                Err(_) => {
                    assert!(Instant::now() < deadline, "daemon did not bind its socket");
                    assert!(child.try_wait().unwrap().is_none(), "daemon exited");
                }
            }
        };
        let answer = client::call(&f.state_dir(), &Request::new("first", Command::Status));
        f.stop();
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
        .arg(f.state_dir())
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
        .arg(f.state_dir())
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
    // Redaction made each of these longer than its limit, so each keeps
    // the longest redacted prefix that fits, then the mark.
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
        // The client and the daemon both redact, so the identical retry is
        // answered from its record only if redaction is a fixed point.
        let retry = f.call(&id, command);
        assert!(retry.replayed, "{:?}", retry.outcome);
        assert_eq!(retry.outcome, first.outcome);
    }
    for (index, original) in summaries_near(2048).iter().enumerate() {
        let outcome = f
            .call(
                &format!("intent-{index}"),
                Command::IntentSet {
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

fn strip_rust_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            out.push(ch);
            while let Some(inner) = chars.next() {
                out.push(inner);
                if inner == '\\' {
                    if let Some(escaped) = chars.next() {
                        out.push(escaped);
                    }
                } else if inner == '"' {
                    break;
                }
            }
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'/') {
            chars.next();
            for inner in chars.by_ref() {
                if inner == '\n' {
                    out.push('\n');
                    break;
                }
            }
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut prev = '\0';
            for inner in chars.by_ref() {
                if prev == '*' && inner == '/' {
                    break;
                }
                if inner == '\n' {
                    out.push('\n');
                }
                prev = inner;
            }
            continue;
        }
        out.push(ch);
    }
    out
}

fn has_word_call(src: &str, word: &str) -> bool {
    let needle = format!("{word}(");
    let mut rest = src;
    while let Some(at) = rest.find(&needle) {
        let boundary = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
        if boundary {
            return true;
        }
        rest = &rest[at + needle.len()..];
    }
    false
}

fn launches_socket(src: &str) -> bool {
    src.contains("\"--state-dir\"")
        || src.contains("daemon.sock")
        || has_word_call(src, "coordinator")
}

fn collect_rs(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap();
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn skip_ws(src: &str, mut index: usize) -> usize {
    while src[index..].starts_with(|ch: char| ch.is_whitespace()) {
        index += src[index..].chars().next().unwrap().len_utf8();
    }
    index
}

fn rust_string_at(src: &str, index: usize) -> Option<(String, usize)> {
    let index = skip_ws(src, index);
    if !src[index..].starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = src[index + 1..].chars();
    let mut consumed = index + 1;
    while let Some(ch) = chars.next() {
        consumed += ch.len_utf8();
        if ch == '\\' {
            let escaped = chars.next()?;
            consumed += escaped.len_utf8();
            out.push(escaped);
        } else if ch == '"' {
            return Some((out, consumed));
        } else {
            out.push(ch);
        }
    }
    None
}

fn line_start(src: &str, index: usize) -> usize {
    src[..index].rfind('\n').map(|at| at + 1).unwrap_or(0)
}

fn ident_at(line: &str, after: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix(after)?.trim_start();
    let name: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

fn enclosing(src: &str, index: usize) -> (Option<String>, String) {
    let mut fn_name = None;
    let mut cursor = index;
    while fn_name.is_none() && cursor > 0 {
        let start = line_start(src, cursor.saturating_sub(1));
        let line = &src[start
            ..src[start..]
                .find('\n')
                .map(|at| start + at)
                .unwrap_or(src.len())];
        fn_name = ident_at(line, "fn ");
        cursor = start;
        if start == 0 {
            break;
        }
    }
    let mut owner = None;
    cursor = line_start(src, index);
    while cursor > 0 && owner.is_none() {
        let start = line_start(src, cursor.saturating_sub(1));
        let end = src[start..]
            .find('\n')
            .map(|at| start + at)
            .unwrap_or(src.len());
        let line = &src[start..end];
        if line == "}" {
            break;
        }
        owner = ident_at(line, "impl ");
        cursor = start;
        if start == 0 {
            break;
        }
    }
    (
        owner,
        fn_name.expect("scratch_dir call is inside a function"),
    )
}

fn call_literals(src: &str, owner: Option<&str>, func: &str) -> (Vec<String>, bool) {
    let needle = match owner {
        Some(owner) => format!("{owner}::{func}("),
        None => format!("{func}("),
    };
    let mut literals = Vec::new();
    let mut unbounded = false;
    let mut rest_at = 0;
    while let Some(at) = src[rest_at..].find(&needle) {
        let at = rest_at + at;
        let boundary = src[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_' && ch != ':');
        let after = at + needle.len();
        let definition = src[..at].ends_with("fn ");
        if boundary && !definition {
            match rust_string_at(src, after) {
                Some((literal, consumed)) => {
                    literals.push(literal);
                    rest_at = consumed;
                    continue;
                }
                None => {
                    if let Some((expanded, consumed)) = expand_format_arg(src, after) {
                        literals.extend(expanded);
                        rest_at = consumed;
                        continue;
                    }
                    unbounded = true;
                }
            }
        }
        rest_at = after;
    }
    (literals, unbounded)
}

const MACOS_TEMP_PARENT: usize = 56;
const CANONICAL_TMP_PARENT: usize = 12;
const PID_DIGITS: usize = 5;
const COUNTER_DIGITS: usize = 1;
const SCRATCH_SUFFIX: &str = "-00000000";

struct SocketUse {
    dir: String,
    rel: &'static str,
    parent: usize,
}

fn socket_len(item: &SocketUse) -> usize {
    item.parent + 1 + item.dir.len() + 1 + item.rel.len() + 1 + "daemon.sock".len()
}

enum Part {
    Text(String),
    Positional,
    Named(String),
}

fn template_parts(template: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            if chars.peek() == Some(&'{') {
                chars.next();
                text.push('{');
                continue;
            }
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            let mut name = String::new();
            for inner in chars.by_ref() {
                if inner == '}' {
                    break;
                }
                name.push(inner);
            }
            if name.contains([':', '{', '}']) {
                panic!("format hole {name} is not a plain name");
            }
            if name.is_empty() {
                parts.push(Part::Positional);
            } else {
                parts.push(Part::Named(name));
            }
            continue;
        }
        if ch == '}' && chars.peek() == Some(&'}') {
            chars.next();
            text.push('}');
            continue;
        }
        text.push(ch);
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    parts
}

fn matching_close(src: &str, open: usize, open_ch: char, close_ch: char) -> usize {
    let mut depth = 0usize;
    let mut index = open;
    while index < src.len() {
        let ch = src[index..].chars().next().unwrap();
        if ch == '"' {
            let Some((_, next)) = rust_string_at(src, index) else {
                return src.len();
            };
            index = next;
            continue;
        }
        if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                return index + ch.len_utf8();
            }
        }
        index += ch.len_utf8();
    }
    src.len()
}

fn first_brace(src: &str, from: usize) -> Option<usize> {
    let mut index = from;
    while index < src.len() {
        let ch = src[index..].chars().next().unwrap();
        if ch == '"' {
            let (_, next) = rust_string_at(src, index)?;
            index = next;
            continue;
        }
        if ch == '{' {
            return Some(index);
        }
        index += ch.len_utf8();
    }
    None
}

fn line_end(src: &str, start: usize) -> usize {
    src[start..]
        .find('\n')
        .map(|at| start + at)
        .unwrap_or(src.len())
}

fn fn_name_at_line(line: &str) -> Option<String> {
    let line = line.trim_start();
    let rest = line
        .strip_prefix("pub async fn ")
        .or_else(|| line.strip_prefix("async fn "))
        .or_else(|| line.strip_prefix("pub fn "))
        .or_else(|| line.strip_prefix("fn "))?;
    let name: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

fn nearest_fn_body(src: &str, index: usize) -> (String, String) {
    let mut line_at = line_start(src, index);
    loop {
        let end = line_end(src, line_at);
        if let Some(name) = fn_name_at_line(&src[line_at..end])
            && let Some(open) = first_brace(src, line_at)
        {
            let close = matching_close(src, open, '{', '}');
            if open <= index && index < close {
                return (name, src[line_at..close].to_string());
            }
        }
        if line_at == 0 {
            break;
        }
        line_at = line_start(src, line_at - 1);
    }
    panic!("socket path is outside a function");
}

fn covering_impl(src: &str, index: usize) -> Option<String> {
    let mut line_at = line_start(src, index);
    loop {
        let end = line_end(src, line_at);
        let trimmed = src[line_at..end].trim_start();
        if (trimmed.starts_with("impl ") || trimmed.starts_with("impl<"))
            && let Some(open) = first_brace(src, line_at)
        {
            let close = matching_close(src, open, '{', '}');
            if open < index && index < close {
                return Some(src[line_at..close].to_string());
            }
        }
        if line_at == 0 {
            break;
        }
        line_at = line_start(src, line_at - 1);
    }
    None
}

fn binding_width(body: &str, name: &str) -> Option<usize> {
    let marker = format!("let {name} =");
    let at = body.find(&marker)?;
    let rest = &body[at + marker.len()..];
    let rhs = &rest[..rest.find(';').unwrap_or(rest.len()).min(300)];
    if rhs.contains("fetch_add") {
        return Some(COUNTER_DIGITS);
    }
    if rhs.contains("as_nanos()") {
        return Some(19);
    }
    if rhs.contains("subsec_nanos()") {
        return Some(9);
    }
    None
}

fn field_width(src: &str, field: &str) -> Option<usize> {
    let needle = format!("{field}: \"");
    let mut best = None;
    let mut rest_at = 0;
    while let Some(found) = src[rest_at..].find(&needle) {
        let at = rest_at + found;
        let boundary = src[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
        let quote = at + needle.len() - 1;
        if !boundary {
            rest_at = quote + 1;
            continue;
        }
        let Some((literal, consumed)) = rust_string_at(src, quote) else {
            break;
        };
        best = Some(best.unwrap_or(0).max(literal.len()));
        rest_at = consumed;
    }
    best
}

fn bare_ident(arg: &str) -> Option<&str> {
    let arg = arg.trim();
    if !arg.is_empty()
        && arg
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        Some(arg)
    } else {
        None
    }
}

fn positional_width(src: &str, body: &str, arg: &str) -> Option<usize> {
    let arg = arg.trim();
    if arg.contains("process::id()") {
        return Some(PID_DIGITS);
    }
    if arg.contains("fetch_add") {
        return Some(COUNTER_DIGITS);
    }
    if arg.ends_with(".name") {
        return field_width(src, "name");
    }
    if let Some((literal, consumed)) = rust_string_at(arg, 0)
        && skip_ws(arg, consumed) == arg.len()
    {
        return Some(literal.len());
    }
    bare_ident(arg).and_then(|ident| binding_width(body, ident))
}

fn argument_width(src: &str, after_paren: usize) -> Option<usize> {
    let after = skip_ws(src, after_paren);
    if let Some((literal, consumed)) = rust_string_at(src, after) {
        let next = skip_ws(src, consumed);
        if next >= src.len() || src[next..].starts_with(',') || src[next..].starts_with(')') {
            return Some(literal.len());
        }
    }
    let mut format_at = after;
    if src[format_at..].starts_with('&') {
        format_at = skip_ws(src, format_at + 1);
    }
    if src[format_at..].starts_with("format!(") {
        return expand_format_arg(src, after)
            .and_then(|(expanded, _)| expanded.iter().map(String::len).max());
    }
    let rest = &src[after..];
    let end = rest
        .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    tuple_heads(&nearest_fn_body(src, after).1)
        .iter()
        .map(String::len)
        .max()
}

fn named_width(
    src: &str,
    body: &str,
    owner: Option<&str>,
    func: &str,
    name: &str,
) -> Option<usize> {
    if let Some(width) = binding_width(body, name) {
        return Some(width);
    }
    let needle = match owner {
        Some(owner) => format!("{owner}::{func}("),
        None => format!("{func}("),
    };
    let mut best = None;
    let mut rest_at = 0;
    let mut saw = false;
    while let Some(found) = src[rest_at..].find(&needle) {
        let at = rest_at + found;
        let boundary = src[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_' && ch != ':');
        let after = at + needle.len();
        let definition = src[..at].ends_with("fn ");
        if boundary && !definition {
            let width = argument_width(src, after)?;
            saw = true;
            best = Some(best.unwrap_or(0).max(width));
        }
        rest_at = after;
    }
    if saw {
        return best;
    }
    field_width(src, name)
}

fn split_args(src: &str, mut index: usize) -> Vec<String> {
    index = skip_ws(src, index);
    if src[index..].starts_with(',') {
        index += 1;
    }
    let mut args = Vec::new();
    loop {
        index = skip_ws(src, index);
        if index >= src.len() || src[index..].starts_with(')') {
            break;
        }
        let start = index;
        let mut depth = 0i32;
        while index < src.len() {
            let ch = src[index..].chars().next().unwrap();
            let width = ch.len_utf8();
            if ch == '"' {
                let Some((_, next)) = rust_string_at(src, index) else {
                    break;
                };
                index = next;
                continue;
            }
            if matches!(ch, '(' | '[' | '{') {
                depth += 1;
                index += width;
                continue;
            }
            if matches!(ch, ')' | ']' | '}') {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                index += width;
                continue;
            }
            if ch == ',' && depth == 0 {
                break;
            }
            index += width;
        }
        let arg = src[start..index].trim();
        if !arg.is_empty() {
            args.push(arg.to_string());
        }
        index = skip_ws(src, index);
        if index < src.len() && src[index..].starts_with(',') {
            index += 1;
            continue;
        }
        break;
    }
    args
}

fn render_dir(
    src: &str,
    path: &std::path::Path,
    owner: Option<&str>,
    func: &str,
    body: &str,
    template: &str,
    after_template: usize,
) -> String {
    let args = split_args(src, after_template);
    let mut arg_at = 0usize;
    let mut dir = String::new();
    for part in template_parts(template) {
        match part {
            Part::Text(text) => dir.push_str(&text),
            Part::Positional => {
                let arg = args.get(arg_at).unwrap_or_else(|| {
                    panic!(
                        "{}: {template} in {func} is missing an argument",
                        path.display()
                    )
                });
                arg_at += 1;
                let width = positional_width(src, body, arg).unwrap_or_else(|| {
                    panic!(
                        "{}: {template} in {func} uses {arg}, and the length check cannot see its width",
                        path.display()
                    )
                });
                dir.push_str(&"N".repeat(width));
            }
            Part::Named(name) => {
                let width = named_width(src, body, owner, func, &name).unwrap_or_else(|| {
                    panic!(
                        "{}: {template} in {func} uses {{{name}}}, and the length check cannot see its width",
                        path.display()
                    )
                });
                dir.push_str(&"N".repeat(width));
            }
        }
    }
    dir
}

fn tuple_heads(src: &str) -> Vec<String> {
    let mut heads = Vec::new();
    let mut index = 0;
    while index < src.len() {
        let ch = src[index..].chars().next().unwrap();
        if ch == '"' {
            let Some((_, next)) = rust_string_at(src, index) else {
                break;
            };
            index = next;
            continue;
        }
        if ch == '(' {
            let prev_ok = src[..index]
                .chars()
                .next_back()
                .is_none_or(|prev| !prev.is_ascii_alphanumeric() && prev != '_');
            if prev_ok
                && let Some((literal, after)) = rust_string_at(src, skip_ws(src, index + 1))
                && !literal.contains('{')
                && src[skip_ws(src, after)..].starts_with(',')
            {
                heads.push(literal);
            }
        }
        index += ch.len_utf8();
    }
    heads
}

fn label_variants(template: &str, heads: &[String]) -> Option<Vec<String>> {
    let parts = template_parts(template);
    let dynamic = parts
        .iter()
        .filter(|part| !matches!(part, Part::Text(_)))
        .count();
    if dynamic == 0 {
        return Some(vec![template.to_string()]);
    }
    if dynamic != 1 || heads.is_empty() || !parts.iter().any(|part| matches!(part, Part::Named(_)))
    {
        return None;
    }
    Some(
        heads
            .iter()
            .map(|head| {
                let mut out = String::new();
                for part in &parts {
                    match part {
                        Part::Text(text) => out.push_str(text),
                        Part::Named(_) => out.push_str(head),
                        Part::Positional => {}
                    }
                }
                out
            })
            .collect(),
    )
}

fn expand_format_arg(src: &str, index: usize) -> Option<(Vec<String>, usize)> {
    let mut index = skip_ws(src, index);
    if src[index..].starts_with('&') {
        index = skip_ws(src, index + 1);
    }
    if !src[index..].starts_with("format!(") {
        return None;
    }
    let open = index + "format!(".len() - 1;
    let (template, _) = rust_string_at(src, skip_ws(src, open + 1))?;
    let end = matching_close(src, open, '(', ')');
    let heads = tuple_heads(&nearest_fn_body(src, index).1);
    Some((label_variants(&template, &heads)?, end))
}

fn skip_arg(src: &str, mut index: usize) -> usize {
    index = skip_ws(src, index);
    let mut depth = 0i32;
    while index < src.len() {
        let ch = src[index..].chars().next().unwrap();
        let width = ch.len_utf8();
        if ch == '"' {
            let Some((_, next)) = rust_string_at(src, index) else {
                return index;
            };
            index = next;
            continue;
        }
        if matches!(ch, '(' | '[' | '{') {
            depth += 1;
            index += width;
            continue;
        }
        if matches!(ch, ')' | ']' | '}') {
            if depth == 0 {
                return index;
            }
            depth -= 1;
            index += width;
            continue;
        }
        if ch == ',' && depth == 0 {
            return skip_ws(src, index + width);
        }
        index += width;
    }
    index
}

fn prefixes_at(src: &str, path: &std::path::Path, call_at: usize, prefix_at: usize) -> Vec<String> {
    let after = skip_ws(src, prefix_at);
    if let Some((literal, _)) = rust_string_at(src, after) {
        return vec![literal];
    }
    let marker = if src[after..].starts_with("&format!(") {
        "&format!("
    } else if src[after..].starts_with("format!(") {
        "format!("
    } else {
        ""
    };
    if marker.is_empty() {
        panic!(
            "{} builds a socket directory from a value the length check cannot see",
            path.display()
        );
    }
    let quoted = skip_ws(src, after + marker.len());
    let (template, _) = rust_string_at(src, quoted)
        .unwrap_or_else(|| panic!("format template in {}", path.display()));
    let (owner, func) = enclosing(src, call_at);
    let (literals, unbounded) = call_literals(src, owner.as_deref(), &func);
    assert!(
        !unbounded && !literals.is_empty(),
        "{} builds a socket directory as {template} in {func} from a value the length check cannot see",
        path.display()
    );
    let static_prefix = template.split('{').next().unwrap_or("");
    let fn_at = src[..call_at]
        .rfind(&format!("fn {func}"))
        .unwrap_or(call_at);
    let cap = src[fn_at..call_at].contains(".take(12)");
    literals
        .into_iter()
        .map(|literal| {
            let piece: String = if cap {
                literal.chars().take(12).collect()
            } else {
                literal
            };
            format!("{static_prefix}{piece}")
        })
        .collect()
}

fn state_rels(src: &str) -> &'static [&'static str] {
    if src.contains(concat!(".join(\"", "state2\")")) {
        &["state", "state2"]
    } else {
        &["state"]
    }
}

fn windows_crate(raw: &str) -> bool {
    raw.lines().take(12).any(|line| {
        let line = line.trim();
        line.starts_with("#![cfg(windows)]") || line.starts_with("#![cfg(all(windows")
    })
}

fn push_scratch(src: &str, path: &std::path::Path, uses: &mut Vec<SocketUse>) {
    let rels = state_rels(src);
    for (needle, in_parent) in [
        (concat!("scratch_", "dir("), false),
        (concat!("scratch_", "dir_in("), true),
    ] {
        let mut rest_at = 0;
        while let Some(found) = src[rest_at..].find(needle) {
            let at = rest_at + found;
            let boundary = src[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
            let after = at + needle.len();
            if !boundary {
                rest_at = after;
                continue;
            }
            let prefix_at = if in_parent {
                skip_arg(src, after)
            } else {
                after
            };
            let parent = if in_parent && src[after..prefix_at].contains("\"/tmp\"") {
                CANONICAL_TMP_PARENT
            } else {
                MACOS_TEMP_PARENT
            };
            for prefix in prefixes_at(src, path, at, prefix_at) {
                let dir = format!("{prefix}{SCRATCH_SUFFIX}");
                for rel in rels {
                    uses.push(SocketUse {
                        dir: dir.clone(),
                        rel,
                        parent,
                    });
                }
            }
            rest_at = prefix_at.max(after);
        }
    }
}

fn push_temp(src: &str, path: &std::path::Path, uses: &mut Vec<SocketUse>) {
    let needle = concat!("temp_", "dir()");
    let mut rest_at = 0;
    while let Some(found) = src[rest_at..].find(needle) {
        let at = rest_at + found;
        let boundary = src[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_');
        rest_at = at + needle.len();
        if !boundary {
            continue;
        }
        let window_end = (rest_at + 500).min(src.len());
        let Some(format_rel) = src[rest_at..window_end].find("format!(") else {
            continue;
        };
        let format_at = rest_at + format_rel;
        let quoted = skip_ws(src, format_at + "format!(".len());
        let (template, after_str) = rust_string_at(src, quoted).unwrap_or_else(|| {
            panic!(
                "{}: format template after a temporary directory",
                path.display()
            )
        });
        let (owner, func) = enclosing(src, at);
        let body = nearest_fn_body(src, at).1;
        let launches = launches_socket(&body)
            || (func == "new"
                && covering_impl(src, at).is_some_and(|impl_body| launches_socket(&impl_body)));
        if !launches {
            continue;
        }
        let dir = render_dir(
            src,
            path,
            owner.as_deref(),
            &func,
            &body,
            &template,
            after_str,
        );
        let rels = if body.contains(concat!(".join(\"", "state2\")")) {
            &["state", "state2"][..]
        } else {
            &["state"][..]
        };
        for rel in rels {
            uses.push(SocketUse {
                dir: dir.clone(),
                rel,
                parent: MACOS_TEMP_PARENT,
            });
        }
    }
}

fn fixture_socket_uses() -> Vec<SocketUse> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files = Vec::new();
    collect_rs(&root, &mut files);
    let mut uses = Vec::new();
    for path in files {
        if path.ends_with("support/mod.rs") {
            continue;
        }
        let raw = fs::read_to_string(&path).unwrap();
        if windows_crate(&raw) {
            continue;
        }
        let src = strip_rust_comments(&raw);
        if !launches_socket(&src) {
            continue;
        }
        push_scratch(&src, &path, &mut uses);
        push_temp(&src, &path, &mut uses);
    }
    uses.sort_by(|left, right| {
        left.dir
            .cmp(&right.dir)
            .then(left.rel.cmp(right.rel))
            .then(left.parent.cmp(&right.parent))
    });
    uses.dedup_by(|left, right| {
        left.dir == right.dir && left.rel == right.rel && left.parent == right.parent
    });
    uses
}

fn inventory(uses: &[SocketUse]) -> String {
    let mut lines: Vec<String> = uses
        .iter()
        .map(|item| {
            format!(
                "{} {}/{}/daemon.sock parent {}",
                socket_len(item),
                item.dir,
                item.rel,
                item.parent
            )
        })
        .collect();
    lines.sort();
    lines.join("\n")
}

fn require(uses: &[SocketUse], dir: &str, rel: &str, parent: usize, len: usize, listed: &str) {
    let found = uses
        .iter()
        .find(|item| item.dir == dir && item.rel == rel && item.parent == parent)
        .unwrap_or_else(|| panic!("missing {dir}/{rel} under a {parent}-byte parent\n{listed}"));
    assert_eq!(socket_len(found), len, "{dir}/{rel}\n{listed}");
}

#[test]
fn fixture_socket_paths_fit_under_a_56_byte_macos_temp_dir() {
    let uses = fixture_socket_uses();
    let listed = inventory(&uses);
    for prefix in [
        "ls-capture-codex",
        "ls-st-hist",
        "ls-gemini",
        "ls-statusline",
        "ls-line-down",
    ] {
        let dir = format!("{prefix}{SCRATCH_SUFFIX}");
        assert!(
            uses.iter()
                .any(|item| item.dir == dir && item.rel == "state"),
            "scanner missed {prefix}\n{listed}"
        );
    }
    let mut prefixes: Vec<&str> = uses
        .iter()
        .filter(|item| item.dir.ends_with(SCRATCH_SUFFIX))
        .map(|item| item.dir.trim_end_matches(SCRATCH_SUFFIX))
        .collect();
    prefixes.sort();
    prefixes.dedup();
    assert!(
        prefixes.len() >= 20,
        "scanner saw {} scratch prefixes\n{listed}",
        prefixes.len()
    );
    let temporary = uses
        .iter()
        .filter(|item| item.dir.contains('N') && item.rel == "state")
        .count();
    assert!(
        temporary >= 30,
        "temporary-directory sockets: {temporary}\n{listed}"
    );
    for (dir, rel, parent, len) in [
        ("ls-capture-codex-00000000", "state", 56, 100),
        ("ls-inv-s3-tamper-00000000", "state", 56, 100),
        ("ls-graph-golden-00000000", "state", 56, 99),
        ("ls-graph-golden-00000000", "state2", 56, 100),
        ("ls-live-git-trouble-NNNNN", "state", 56, 100),
        ("ls-live-lang-NNNNNN-NNNNN", "state", 56, 100),
        ("ls-promote-repair-NNNNN-N", "state", 56, 100),
        ("ls-d899-NNNNNNN-NNNNN-N", "state", 56, 98),
        ("ls-live-tripwire-NNNNN", "state", 56, 97),
        ("ls-live-refactor-NNNNN", "state", 56, 97),
        ("ls-live-msgpaths-NNNNN", "state", 56, 97),
        ("ls-live-headless-NNNNN", "state", 56, 97),
        ("ls-live-examples-NNNNN", "state", 56, 97),
        ("ls-live-decision-NNNNN", "state", 56, 97),
        ("ls-live-activity-NNNNN", "state", 56, 97),
        ("ls-merge-back-NNNNN-N", "state", 56, 96),
        ("ls-live-heredoc-NNNNN", "state", 56, 96),
        ("ls-live-between-NNNNN", "state", 56, 96),
        ("ls-ver-N-NNNNN-N", "state", 56, 91),
        ("ls-live-sender-NNNNN", "state", 56, 95),
        ("ls-live-revert-NNNNN", "state", 56, 95),
        ("ls-live-scenes-NNNNN", "state", 56, 95),
        ("ls-live-doctor-NNNNN", "state", 56, 95),
        ("ls-live-usage-NNNNN", "state", 56, 94),
        ("ls-live-typed-NNNNN", "state", 56, 94),
        ("ls-live-skill-NNNNN", "state", 56, 94),
        ("ls-live-since-NNNNN", "state", 56, 94),
        ("ls-live-calls-NNNNN", "state", 56, 94),
        ("ls-live-push-NNNNN", "state", 56, 93),
        ("ls-live-plan-NNNNN", "state", 56, 93),
        ("ls-live-land-NNNNN", "state", 56, 93),
        ("ls-wip-NNNNNNN-NNNNN", "state", 56, 95),
        ("ls-backlog-NNNNN", "state", 56, 91),
        ("ls-nonet-NNNNN", "state", 56, 89),
        ("ls-setup-00000000", "state", 12, 48),
        ("lsl-00000000", "state", 12, 43),
        ("lsl-00000000", "state", 56, 87),
        ("lsc-00000000", "state", 56, 87),
        ("ls-s13-lock-00000000", "state", 12, 51),
        ("ls-s15-exit-symlink-replace-00000000", "state", 12, 67),
    ] {
        require(&uses, dir, rel, parent, len, &listed);
    }
    let longest = uses.iter().max_by_key(|item| socket_len(item)).unwrap();
    let shown = format!(
        "{} bytes: {}/{}/daemon.sock under a {}-byte parent; a 5-digit process id is the macOS maximum and a fixture counter is 1 digit",
        socket_len(longest),
        longest.dir,
        longest.rel,
        longest.parent
    );
    assert_eq!(socket_len(longest), 84 + 16, "{shown}\n{listed}");
    assert!(socket_len(longest) <= 100, "{shown}\n{listed}");
}
