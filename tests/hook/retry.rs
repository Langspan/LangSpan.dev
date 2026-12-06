use super::*;
use langspan::protocol::{encode, read_frame};
use std::{
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    thread,
};

const BUDGET_MS: u64 = 1500;

#[path = "retry/late_mark.rs"]
mod late_mark;
#[path = "retry/report.rs"]
mod report;

struct StopProxy(PathBuf);

impl Drop for StopProxy {
    fn drop(&mut self) {
        if let Ok(mut stream) = UnixStream::connect(&self.0) {
            let _ = stream.write_all(b"stop\n");
        }
    }
}

fn through_reader(
    f: &Fixture,
    event: &Value,
    user_level: bool,
    answer: impl FnMut(&Request) -> Option<Response> + Send,
) -> (HookRun, Instant) {
    let proxy = f.base.join("proxy");
    support::private_dir(&proxy);
    with_reader(&proxy, answer, || {
        let result = f.hook_at(event, &proxy, BUDGET_MS, user_level);
        (result, Instant::now())
    })
}

fn with_reader<T>(
    proxy: &std::path::Path,
    mut answer: impl FnMut(&Request) -> Option<Response> + Send,
    run: impl FnOnce() -> T,
) -> T {
    let socket = proxy.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    thread::scope(|scope| {
        scope.spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let Ok(frame) = read_frame(&stream) else {
                    continue;
                };
                if frame == b"stop\n" {
                    break;
                }
                let request = serde_json::from_slice(&frame).unwrap();
                if let Some(response) = answer(&request) {
                    let _ = stream.write_all(&encode(&response).unwrap());
                }
            }
        });
        let _stop = StopProxy(socket);
        run()
    })
}

fn busy(request: &Request) -> Response {
    Response {
        version: request.version,
        request_id: request.request_id.clone(),
        replayed: false,
        generation: 0,
        lease_valid: None,
        outcome: Outcome::Error {
            code: "coordination_unavailable".into(),
            message: "workspace reader busy; retry the identical request ID".into(),
        },
    }
}

fn with_full_reader(f: &Fixture, test: impl FnOnce(&mut (dyn FnMut() + Send))) {
    let database = f.state_dir().join("graph.sqlite3");
    let saved = f.base.join("saved-graph");
    let fifo = f.base.join("reader-gate");
    assert!(
        Process::new("mkfifo")
            .args(["-m", "600"])
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    fs::rename(&database, &saved).unwrap();
    fs::hard_link(&fifo, &database).unwrap();
    thread::scope(|scope| {
        let (sent, answers) = std::sync::mpsc::channel();
        for index in 0..8 {
            let sent = sent.clone();
            scope.spawn(move || {
                let reply = f.call(
                    &format!("fill-{index}"),
                    Command::CheckWrite {
                        session_id: "probe".into(),
                        paths: vec!["a.txt".into()],
                        symbols: vec![],
                    },
                );
                let _ = sent.send(reply.outcome);
            });
        }
        drop(sent);
        assert!(answers.iter().any(|answer| matches!(answer, Outcome::Error { message, .. } if message.contains("workspace reader busy"))));
        let mut release = move || {
            if saved.exists() {
                fs::rename(&saved, &database).unwrap();
                fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&fifo)
                    .unwrap();
                for _ in &answers {}
            }
        };
        test(&mut release);
        release();
    });
}

#[test]
fn capacity_returns_and_the_same_edit_is_admitted_once() {
    let mut f = Fixture::new();
    support::git(&f.root(), &["init", "--quiet"]);
    f.start();
    assert!(matches!(
        f.call(
            "alias",
            Command::WorkspaceRegister {
                workspace_id: "demo".into(),
                root: f.root().to_str().unwrap().into(),
            }
        )
        .outcome,
        Outcome::Workspace { .. }
    ));
    let mut registers = Vec::new();
    let mut admits = Vec::new();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    with_full_reader(&f, |release| {
        let (run, _) = through_reader(&f, &event, true, |request| {
            if matches!(&request.command, Command::WorkspaceRegister { workspace_id, .. } if workspace_id.starts_with("lsh1-root-"))
            {
                registers.push(request.clone());
                let reply = client::call(&f.state_dir(), request).unwrap();
                if registers.len() == 1 {
                    assert_eq!(reply.outcome, busy(request).outcome);
                    release();
                }
                return Some(reply);
            }
            if matches!(request.command, Command::AdmitTool { .. }) {
                admits.push(request.clone());
                if admits.len() == 1 {
                    return Some(busy(request));
                }
            }
            Some(client::call(&f.state_dir(), request).unwrap())
        });
        assert_eq!(run.coverage, "admitted", "{}", run.detail);
    });
    assert_eq!(registers.len(), 2, "{registers:?}");
    assert_eq!(registers[0], registers[1]);
    assert_eq!(admits.len(), 2, "{admits:?}");
    assert_eq!(admits[0], admits[1]);
    assert_eq!(granted(&f.events()), 1);
}

#[test]
fn busy_reader_exhausts_the_original_hook_budget() {
    let mut f = Fixture::new();
    f.start();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt").to_string();
    let config = langspan::hook::Config::new(
        f.state_dir(),
        "demo",
        f.root(),
        langspan::install::Vendor::ClaudeCode,
    );
    assert_eq!(config.budget, Duration::from_millis(BUDGET_MS));
    with_full_reader(&f, |release| {
        let start = Instant::now();
        let deadline = start + config.budget;
        let reply = langspan::hook::claude_code::run_until(event.as_bytes(), &config, deadline);
        let elapsed = start.elapsed();
        release();
        eprintln!(
            "busy hook elapsed {elapsed:?} for {BUDGET_MS} ms budget: {}",
            reply.detail
        );
        assert!(
            elapsed <= Duration::from_millis(BUDGET_MS + 100),
            "{elapsed:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(BUDGET_MS - 100),
            "{elapsed:?}"
        );
        assert!(reply.stdout.is_empty());
        assert!(matches!(reply.coverage, "unavailable" | "timeout"));
    });
    assert_eq!(granted(&f.events()), 0);
}

#[test]
fn a_busy_hook_spaces_its_retries_and_exits_without_a_decision() {
    let mut f = Fixture::new();
    f.start();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let mut attempts = Vec::new();
    let watch = Instant::now();
    let (run, finished) = through_reader(&f, &event, false, |request| {
        if matches!(request.command, Command::WorkspaceRegister { .. })
            && watch.elapsed() < Duration::from_secs(3)
        {
            attempts.push((Instant::now(), request.clone()));
            return Some(busy(request));
        }
        Some(client::call(&f.state_dir(), request).unwrap())
    });
    assert_eq!((run.code, run.stdout.as_str()), (0, ""));
    assert!(matches!(run.coverage.as_str(), "unavailable" | "timeout"));
    assert_eq!(granted(&f.events()), 0);
    assert!(attempts.len() >= 2);
    let elapsed = finished - attempts[0].0;
    assert!(
        elapsed <= Duration::from_millis(BUDGET_MS + 100),
        "{elapsed:?}"
    );
    let delays_ms = [10, 20, 40].into_iter().chain(std::iter::repeat(50));
    for (pair, delay_ms) in attempts.windows(2).zip(delays_ms) {
        assert_eq!(pair[0].1, pair[1].1);
        assert!(pair[1].0 - pair[0].0 >= Duration::from_millis(delay_ms));
    }
}

#[test]
fn a_conflict_after_a_busy_registration_is_denied_on_its_first_answer() {
    let mut f = Fixture::new();
    f.start();
    assert_eq!(
        f.hook(&f.event("PreToolUse", ALICE, "holder", "a.txt"))
            .coverage,
        "admitted"
    );
    let mut refused = false;
    let mut admissions = 0;
    let ordinary = f.hook(&f.event("PreToolUse", BOB, "direct", "a.txt"));
    let event = f.event("PreToolUse", BOB, "edit", "a.txt");
    let (run, _) = through_reader(&f, &event, false, |request| {
        if matches!(request.command, Command::WorkspaceRegister { .. }) && !refused {
            refused = true;
            return Some(busy(request));
        }
        if matches!(request.command, Command::AdmitTool { .. }) {
            admissions += 1;
        }
        Some(client::call(&f.state_dir(), request).unwrap())
    });
    assert!(refused);
    assert_eq!(run.coverage, "denied", "{}", run.detail);
    assert_eq!(run.stdout, ordinary.stdout);
    let value = denial(&run);
    let reason = value["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap();
    assert!(
        reason.contains(ALICE) && reason.contains("a.txt"),
        "{reason}"
    );
    assert_eq!(admissions, 1);
    assert_eq!(granted(&f.events()), 1);
}

#[test]
fn a_lost_admission_reply_replays_the_committed_admission() {
    let mut f = Fixture::new();
    f.start();
    let mut admits = Vec::new();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let (run, _) = through_reader(&f, &event, false, |request| {
        let reply = client::call(&f.state_dir(), request).unwrap();
        if matches!(request.command, Command::AdmitTool { .. }) {
            admits.push((request.clone(), reply.clone()));
            if admits.len() == 1 {
                return None;
            }
        }
        Some(reply)
    });
    assert_eq!(granted(&f.events()), 1);
    assert_eq!(run.coverage, "admitted", "{}", run.detail);
    assert_eq!(admits.len(), 2);
    let (first, replay) = (&admits[0], &admits[1]);
    assert_eq!(first.0, replay.0);
    assert!(!first.1.replayed && replay.1.replayed);
    assert_eq!(replay.1.lease_valid, Some(true));
    assert_eq!(first.1.outcome, replay.1.outcome);
}
