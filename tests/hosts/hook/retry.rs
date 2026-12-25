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
#[path = "retry/pages.rs"]
mod pages;
#[path = "retry/unadmitted.rs"]
mod unadmitted;
#[path = "retry/unanswered.rs"]
mod unanswered;

// The hook on `event` when an answer must come: only the answer ends it,
// not a budget that a busy machine uses up first.
pub(crate) fn answered(event: &Value, state: &std::path::Path) -> langspan::hook::Reply {
    let vendor = langspan::install::Vendor::ClaudeCode;
    let config = langspan::hook::Config::new(state.into(), vendor);
    let far = Instant::now() + Duration::from_secs(60);
    langspan::hook::claude_code::run_until(event.to_string().as_bytes(), &config, far)
}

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
    answer: impl FnMut(&Request) -> Option<Response> + Send,
) -> HookRun {
    let proxy = f.base.join("proxy");
    support::private_dir(&proxy);
    with_reader(&proxy, answer, || f.hook_at(event, &proxy, BUDGET_MS))
}

fn with_reader<T>(
    proxy: &std::path::Path,
    mut answer: impl FnMut(&Request) -> Option<Response> + Send,
    run: impl FnOnce() -> T,
) -> T {
    with_connections(proxy, move |request| answer(request?), run)
}

fn with_connections<T>(
    proxy: &std::path::Path,
    mut answer: impl FnMut(Option<&Request>) -> Option<Response> + Send,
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
                    answer(None);
                    continue;
                };
                if frame == b"stop\n" {
                    break;
                }
                let request = serde_json::from_slice(&frame).unwrap();
                if let Some(response) = answer(Some(&request)) {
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
            message: format!(
                "workspace reader busy; send it again with the same request ID, {:?}",
                request.request_id
            ),
        },
    }
}

#[test]
fn a_hook_asks_at_once_and_does_not_look_first_whether_anybody_is_there() {
    let mut f = Fixture::new();
    f.start(&[]);
    let proxy = f.base.join("proxy");
    support::private_dir(&proxy);
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let mut without_a_request = 0;
    let run = with_connections(
        &proxy,
        |request| {
            without_a_request += usize::from(request.is_none());
            Some(client::call(&f.state_dir(), request?).unwrap())
        },
        || f.hook_at(&event, &proxy, 4000),
    );
    assert_eq!(run.coverage, "admitted", "{}", run.detail);
    assert_eq!(without_a_request, 0);
}

fn start_with_reader_gate(f: &mut Fixture) {
    f.start(&[("LANGSPAN_TEST_WORKSPACE_READER_GATE", "1")]);
}

fn behind_a_held_check(f: &Fixture, test: impl FnOnce(&mut (dyn FnMut() + Send))) {
    let ask = |index| {
        let command = Command::CheckCalls {
            session_id: ALICE.into(),
            calls: Vec::new(),
            renamed: vec!["a".into()],
        };
        f.call(&format!("check-{index}"), command).outcome
    };
    thread::scope(|scope| {
        let ask = &ask;
        let mut asked = vec![scope.spawn(move || ask(0))];
        let gate = support::fixture_entered(&f.state_dir(), "workspace-reading");
        asked.extend((1..20).map(|index| scope.spawn(move || ask(index))));
        let mut release = move || {
            if !asked.is_empty() {
                support::release_fixture(&gate);
            }
            for answer in asked.drain(..) {
                let answer = answer.join().unwrap();
                assert!(
                    !format!("{answer:?}").contains("coordination_unavailable"),
                    "{answer:?}"
                );
            }
        };
        test(&mut release);
        release();
    });
}

#[test]
fn twenty_checks_behind_a_slow_one_wait_their_turn() {
    let mut f = Fixture::new();
    start_with_reader_gate(&mut f);
    behind_a_held_check(&f, |_| {});
}

#[test]
fn a_call_is_answered_beside_two_hundred_open_connections() {
    let mut f = Fixture::new();
    f.start(&[]);
    let socket = f.state_dir().join("daemon.sock");
    let connect = |_| loop {
        if let Ok(stream) = UnixStream::connect(&socket) {
            break stream;
        }
        thread::yield_now();
    };
    let open: Vec<_> = (0..200).map(connect).collect();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let run = f.claude(&event);
    assert_eq!(run.coverage, "admitted", "{}", run.detail);
    drop(open);
}

#[test]
fn capacity_returns_and_the_same_edit_is_admitted_once() {
    let mut f = Fixture::new();
    support::git(&f.work(), &["init", "--quiet"]);
    start_with_reader_gate(&mut f);
    assert!(matches!(
        f.call(
            "alias",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: f.work().to_str().unwrap().into(),
            }
        )
        .outcome,
        Outcome::Workspace { .. }
    ));
    let mut registers = Vec::new();
    let mut admits = Vec::new();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    behind_a_held_check(&f, |release| {
        let run = through_reader(&f, &event, |request| {
            if matches!(&request.command, Command::WorkspaceRegister { workspace_id, .. } if workspace_id.starts_with("lsh1-root-"))
            {
                registers.push(request.clone());
                if registers.len() == 1 {
                    release();
                    return Some(busy(request));
                }
                return Some(client::call(&f.state_dir(), request).unwrap());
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
    start_with_reader_gate(&mut f);
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt").to_string();
    let config = langspan::hook::Config::new(f.state_dir(), langspan::install::Vendor::ClaudeCode);
    assert_eq!(config.budget, Duration::from_millis(BUDGET_MS));
    behind_a_held_check(&f, |release| {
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
            elapsed >= Duration::from_millis(BUDGET_MS - 100),
            "{elapsed:?}"
        );
        assert_eq!(reply.coverage, "denied_unanswered", "{}", reply.detail);
        held_back(&reply.stdout);
    });
    assert_eq!(granted(&f.events()), 0);
    let again = f.claude(&f.event("PreToolUse", ALICE, "again", "a.txt"));
    assert_eq!(again.coverage, "admitted", "{}", again.detail);
    assert_eq!(added_context(&again.stdout), None);
}

#[test]
fn a_restart_just_before_the_report_of_an_edit_leaves_no_hold() {
    let mut f = Fixture::new();
    f.start(&[]);
    let [pre, post] =
        ["PreToolUse", "PostToolUse"].map(|phase| f.event(phase, ALICE, "edit", "a.txt"));
    assert_eq!(f.claude(&pre).coverage, "admitted");
    let (state, proxy) = (f.state_dir(), f.base.join("proxy"));
    support::private_dir(&proxy);
    let mut restarted = false;
    let restarting = |request: &Request| {
        if matches!(request.command, Command::ObserveTool { .. }) && !restarted {
            restarted = true;
            f.stop();
            f.start(&[]);
        }
        Some(client::call(&state, request).unwrap())
    };
    let run = with_reader(&proxy, restarting, || answered(&post, &proxy));
    let lease = identities(ALICE, "edit").admit;
    let status = f.lease_status(&lease);
    assert!(
        restarted && status == LeaseStatus::Completed,
        "{status:?} {}",
        run.detail
    );
}

#[test]
fn a_blocking_transport_read_after_busy_stops_at_the_hook_budget() {
    let f = Fixture::new();
    let proxy = f.base.join("proxy");
    support::private_dir(&proxy);
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt").to_string();
    let config = langspan::hook::Config::new(proxy.clone(), langspan::install::Vendor::ClaudeCode);
    assert_eq!(config.budget, Duration::from_millis(BUDGET_MS));
    let (returned, release) = std::sync::mpsc::channel::<()>();
    let mut attempts = 0;
    let attempts_ref = &mut attempts;
    let (reply, elapsed) = with_reader(
        &proxy,
        move |request| {
            assert!(matches!(request.command, Command::WorkspaceRegister { .. }));
            *attempts_ref += 1;
            if *attempts_ref == 1 {
                return Some(busy(request));
            }
            assert_eq!(
                release.recv_timeout(Duration::from_secs(30)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
                "the hook waited for the reply past its budget"
            );
            None
        },
        || {
            let start = Instant::now();
            let reply = langspan::hook::claude_code::run_until(
                event.as_bytes(),
                &config,
                start + config.budget,
            );
            let elapsed = start.elapsed();
            drop(returned);
            (reply, elapsed)
        },
    );
    assert_eq!(attempts, 2);
    assert!(
        elapsed >= Duration::from_millis(BUDGET_MS - 100),
        "{elapsed:?}: {}",
        reply.detail
    );
    assert_eq!(reply.coverage, "timeout", "{}", reply.detail);
    allowed_uncoordinated(&reply.stdout);
}

#[test]
fn a_busy_hook_spaces_its_retries_and_exits_without_a_decision() {
    let mut f = Fixture::new();
    f.start(&[]);
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let mut attempts = Vec::new();
    let started = Instant::now();
    let run = through_reader(&f, &event, |request| {
        if matches!(request.command, Command::WorkspaceRegister { .. }) {
            assert!(attempts.len() <= BUDGET_MS as usize / 10);
            attempts.push((Instant::now(), request.clone()));
            return Some(busy(request));
        }
        Some(client::call(&f.state_dir(), request).unwrap())
    });
    let elapsed = started.elapsed();
    let (budget, slack) = (Duration::from_millis(BUDGET_MS), Duration::from_millis(100));
    assert!(elapsed >= budget - slack, "{elapsed:?}");
    let first = attempts.first().expect("a registration").0;
    if first - started < budget - slack {
        assert!(attempts.len() >= 2, "{:?}", first - started);
    }
    for (at, _) in &attempts {
        let late = *at - first;
        assert!(late <= budget + slack, "{late:?}");
    }
    allowed_uncoordinated(&run.stdout);
    assert!(matches!(run.coverage.as_str(), "unavailable" | "timeout"));
    assert_eq!(granted(&f.events()), 0);
    let asked = &attempts[0].1.request_id;
    let (lookup, late): (Vec<_>, Vec<_>) = attempts
        .iter()
        .partition(|(_, request)| request.request_id == *asked);
    let why = "at most 25 ms are left then, and tries wait 10 and 20 ms";
    assert!(late.len() <= 2, "{why}: {late:?}");
    for question in [lookup, late] {
        let delays_ms = [10, 20, 40].into_iter().chain(std::iter::repeat(50));
        for (pair, delay_ms) in question.windows(2).zip(delays_ms) {
            assert_eq!(pair[0].1, pair[1].1);
            assert!(pair[1].0 - pair[0].0 >= Duration::from_millis(delay_ms));
        }
    }
}

#[test]
fn a_conflict_after_a_busy_registration_is_denied_on_its_first_answer() {
    let mut f = Fixture::new();
    f.start(&[]);
    assert_eq!(
        f.claude(&f.event("PreToolUse", ALICE, "holder", "a.txt"))
            .coverage,
        "admitted"
    );
    let mut refused = false;
    let mut admissions = 0;
    let ordinary = f.claude(&f.event("PreToolUse", BOB, "direct", "a.txt"));
    let event = f.event("PreToolUse", BOB, "edit", "a.txt");
    let run = through_reader(&f, &event, |request| {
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
    let reason = run.reason();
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
    f.start(&[]);
    let mut admits = Vec::new();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let run = through_reader(&f, &event, |request| {
        let reply = client::call(&f.state_dir(), request).unwrap();
        if matches!(request.command, Command::AdmitTool { .. }) {
            admits.push((request.clone(), reply.clone()));
            if admits.len() == 1 {
                return None;
            }
        }
        Some(reply)
    });
    let answer = (&run.coverage, &run.detail, admits.len());
    assert_eq!(granted(&f.events()), 1, "{answer:?}");
    assert_eq!(run.coverage, "admitted", "{}", run.detail);
    assert_eq!(admits.len(), 2);
    let (first, replay) = (&admits[0], &admits[1]);
    assert_eq!(first.0, replay.0);
    assert!(!first.1.replayed && replay.1.replayed);
    assert_eq!(replay.1.lease_valid, Some(true));
    assert_eq!(first.1.outcome, replay.1.outcome);
}
