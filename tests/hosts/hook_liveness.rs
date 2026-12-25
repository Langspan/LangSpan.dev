#![cfg(unix)]
//! Liveness from recent hook runs (roadmap J12). Child processes run the hook
//! against a real daemon with constructed events and a captured resume.

use crate::{fixture_name, support};

#[path = "../../crates/langspan-core/tests/support/records.rs"]
mod records;

use langspan::{
    ipc::client,
    protocol::{Request, Response},
};
use langspan_core::{
    Briefing, Command, Event, LivenessStatus, Outcome, SESSION_SEEN_INTERVAL_MS, State,
    StatusSummary,
};
use records::Brief;
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

/// How long a test waits for a coordinator it started, at most: a guard
/// against a hang, not a margin; on a busy machine a start can take far
/// longer than any fixed margin, and no test here checks how long (#887).
const START_HANG: Duration = Duration::from_secs(150);

static NEXT: AtomicU64 = AtomicU64::new(0);
const ALICE: &str = "00000000-0000-4000-8000-0000000000a1";
const BOB: &str = "00000000-0000-4000-8000-0000000000b2";

struct Fixture {
    base: PathBuf,
    child: Option<Child>,
}

impl Fixture {
    fn new() -> Self {
        Self::with_periodic_probes(true)
    }
    fn with_periodic_probes(poll: bool) -> Self {
        let base = support::scratch_dir("ls-seen");
        let root = base.join("work");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("a.txt"), "hello\n").unwrap();
        let mut fixture = Self { base, child: None };
        fixture.start(poll);
        fixture
    }
    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }
    fn root(&self) -> PathBuf {
        self.base.join("work")
    }
    fn start(&mut self, poll: bool) {
        self.child = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .env(
                    "LANGSPAN_TEST_MANUAL_LIVENESS",
                    if poll { "0" } else { "1" },
                )
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        support::wait_for("daemon readiness", START_HANG, || {
            client::call(&self.state_dir(), &request("ready", Command::Status))
                .map_err(|error| error.to_string())
        });
    }
    fn call(&self, id: &str, command: Command) -> Response {
        client::call(&self.state_dir(), &request(id, command)).unwrap()
    }
    fn status(&self) -> (State, StatusSummary) {
        match self.call("read", Command::Status).outcome {
            Outcome::Status { state, summary } => (state, summary.unwrap()),
            other => panic!("{other:?}"),
        }
    }
    /// What Bob would be told now, without delivering it.
    fn bobs_briefing(&self) -> Briefing {
        let id = format!("look-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        match self
            .call(
                &id,
                Brief {
                    max_peers: 8,
                    ..Brief::default()
                }
                .of(format!("claude-code.{BOB}")),
            )
            .outcome
        {
            Outcome::Briefing { briefing } => briefing,
            other => panic!("{other:?}"),
        }
    }
    /// One Claude Code hook run, as the host would start it.
    fn hook(&self, event: &Value) -> String {
        self.hook_with_pid(event, "")
    }
    fn hook_with_pid(&self, event: &Value, pid: &str) -> String {
        let mut command =
            support::hook_command(&self.state_dir(), "claude-code", "work", &self.root(), &[]);
        command.env("LANGSPAN_TEST_HOST_PID", pid);
        let output = support::hook_output(&mut command, event);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        diagnostic["coverage"].as_str().unwrap().to_owned()
    }
    fn prompt(&self, session: &str, text: &str) {
        self.hook(&json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.root(),
            "hook_event_name": "UserPromptSubmit", "prompt": text,
        }));
    }
    fn read(&self, session: &str, call: &str) -> String {
        self.hook(&json!({
            "session_id": session, "cwd": self.root(), "hook_event_name": "PostToolUse",
            "tool_name": "Read", "tool_use_id": call,
            "tool_input": {"file_path": self.root().join("a.txt")},
            "tool_response": {"type": "text"},
        }))
    }
    fn sightings(&self, session: &str) -> usize {
        self.recorded(
            |event| matches!(event, Event::SessionSeen { session_id, .. } if session_id == session),
        )
    }
    fn recorded(&self, wanted: impl Fn(&Event) -> bool) -> usize {
        let mut after = 0;
        let mut count = 0;
        loop {
            let events = match self
                .call("events", Command::Events { after, limit: 100 })
                .outcome
            {
                Outcome::Events { events } => events,
                other => panic!("{other:?}"),
            };
            let Some(last) = events.last() else {
                return count;
            };
            after = last.seq;
            count += events
                .iter()
                .filter(|recorded| wanted(&recorded.event))
                .count();
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn request(id: &str, command: Command) -> Request {
    Request::new(id, command)
}

fn lists(briefing: &Briefing, session: &str) -> bool {
    briefing.peers.iter().any(|peer| peer.session_id == session)
}

#[test]
fn a_burst_of_one_hundred_hook_runs_records_at_most_one_sighting_per_interval() {
    let f = Fixture::new();
    let alice = format!("claude-code.{ALICE}");
    let started = Instant::now();
    for call in 0..100 {
        assert_eq!(f.read(ALICE, &format!("read-{call}")), "read_recorded");
    }
    let elapsed = started.elapsed().as_millis() as u64;
    let seen = f.sightings(&alice);
    assert!(seen >= 1, "a hook run that reached the daemon is recorded");
    assert!(
        seen as u64 <= 1 + elapsed / SESSION_SEEN_INTERVAL_MS,
        "{seen} sightings in {elapsed} ms"
    );
    let (_, summary) = f.status();
    let age = summary.last_hook_age_ms[&alice];
    assert!(age <= elapsed + 5_000, "{age}");
}

#[test]
fn a_host_process_that_exits_drops_its_session_from_a_peers_briefing() {
    let f = Fixture::new();
    let alice = format!("claude-code.{ALICE}");
    f.prompt(ALICE, "Trace the upload failure");
    f.prompt(BOB, "Fix the upload handler");
    let mut host = Process::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let attached = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["session", "attach-pid", &alice])
        .arg(host.id().to_string())
        .args(["--request-id", "attach-host", "--state-dir"])
        .arg(f.state_dir())
        .output()
        .unwrap();
    if !attached.status.success() {
        let _ = host.kill();
        let _ = host.wait();
        panic!("{}", String::from_utf8_lossy(&attached.stderr));
    }
    assert!(lists(&f.bobs_briefing(), &alice));
    let leases_before = f.status().0.leases().clone();
    host.kill().unwrap();
    host.wait().unwrap();
    let state = support::wait_for("observed exit", Duration::from_secs(20), || {
        let (state, _) = f.status();
        (state.session_liveness()[&alice].status == LivenessStatus::Exited)
            .then_some(state)
            .ok_or_else(|| "host exit has not been observed".into())
    });
    assert_eq!(
        *state.leases(),
        leases_before,
        "unrelated admissions changed"
    );
    let briefing = f.bobs_briefing();
    assert!(!lists(&briefing, &alice), "{briefing:?}");
    f.read(ALICE, "after-exit");
    let briefing = f.bobs_briefing();
    assert!(!lists(&briefing, &alice), "{briefing:?}");
}

/// Issue: a lead adopted a worker's leftovers the moment the worker's
/// process exited, and was refused `session_live` for 5-10 s, until the
/// periodic probe reached it. Periodic probes are off here, so only the
/// adoption's own probe can see the exit.
#[test]
fn an_adoption_right_after_the_host_exits_is_made_without_waiting_for_a_periodic_probe() {
    let f = Fixture::with_periodic_probes(false);
    let alice = format!("claude-code.{ALICE}");
    let bob = format!("claude-code.{BOB}");
    f.prompt(ALICE, "Trace the upload failure");
    f.prompt(BOB, "Fix the upload handler");
    let mut host = Process::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let attached = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["session", "attach-pid", &alice])
        .arg(host.id().to_string())
        .args(["--request-id", "attach-host", "--state-dir"])
        .arg(f.state_dir())
        .output()
        .unwrap();
    if !attached.status.success() {
        let _ = host.kill();
        let _ = host.wait();
        panic!(
            "{}{}",
            String::from_utf8_lossy(&attached.stdout),
            String::from_utf8_lossy(&attached.stderr)
        );
    }
    let adopt = |id: &str| {
        f.call(
            id,
            Command::Adopt {
                session_id: bob.clone(),
                from: alice.clone(),
                same_task: false,
            },
        )
        .outcome
    };
    let live = adopt("adopt-live");
    assert!(
        matches!(&live, Outcome::Error { code, .. } if code == "session_live"),
        "{live:?}"
    );
    host.kill().unwrap();
    host.wait().unwrap();
    let adopted = adopt("adopt-exited");
    assert!(matches!(adopted, Outcome::Adopted { .. }), "{adopted:?}");
    let ended = |event: &Event| matches!(event, Event::SessionEnded { session_id, .. } if *session_id == alice);
    assert_eq!(f.recorded(ended), 1, "the exit ended the session once");
    let again = adopt("adopt-exited");
    assert!(
        matches!(again, Outcome::Adopted { .. }),
        "a retry replays: {again:?}"
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_resumed_claude_session_rejoins_its_peer_with_only_new_leases() {
    resume_after_exit(false);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_resumed_claude_session_keeps_a_polled_lease_completed() {
    resume_after_exit(true);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn resume_after_exit(poll_first: bool) {
    use langspan_core::LeaseStatus::{Active, Completed, Invalidated};
    let f = Fixture::with_periodic_probes(poll_first);
    let mut resume: Value = serde_json::from_str(include_str!(
        "../../fixtures/claude-code-2.1.336-resume.json"
    ))
    .unwrap();
    resume["cwd"] = json!(f.root());
    let host_session = resume["session_id"].as_str().unwrap();
    let lead = format!("claude-code.{host_session}");
    let mut startup = resume.clone();
    startup["source"] = json!("startup");
    let mut old = Process::new("cat").stdin(Stdio::piped()).spawn().unwrap();
    let new_pid = std::process::id().to_string();
    f.hook_with_pid(&startup, &old.id().to_string());
    f.prompt(host_session, "Trace the upload failure");
    f.prompt(BOB, "Review the lead's changes");
    assert!(lists(&f.bobs_briefing(), &lead));
    let admit = |id: &str, owner: &str, path: &str| {
        let result = f.call(
            id,
            Command::Admit {
                session_id: owner.into(),
                paths: vec![path.into()],
                ttl_ms: 60_000,
            },
        );
        assert!(
            matches!(result.outcome, Outcome::Admitted { .. }),
            "{result:?}"
        );
        result
    };
    admit("old-lease", &lead, "a.txt");
    admit("peer-lease", &format!("claude-code.{BOB}"), "b.txt");
    f.hook_with_pid(&resume, &new_pid);
    assert_eq!(
        f.status()
            .0
            .session_liveness()
            .get(&lead)
            .map(|liveness| liveness.process.pid),
        Some(old.id()),
        "startup should bind the old host"
    );
    old.kill().unwrap();
    old.wait().unwrap();
    f.hook_with_pid(&startup, &new_pid);
    let before = support::wait_for("old lease disposition", Duration::from_secs(20), || {
        let state = client::full_state(&f.state_dir()).unwrap();
        let expected = if poll_first { Completed } else { Active };
        let lease = state.leases().get("old-lease").map(|lease| &lease.status);
        if lease == Some(&expected) {
            Ok(state)
        } else {
            Err(format!("old lease: {lease:?}"))
        }
    });
    assert_eq!(before.session_liveness()[&lead].process.pid, old.id());
    let peer = before.leases().get("peer-lease").expect("peer admission");
    assert_eq!(peer.status, Active);

    f.hook_with_pid(&resume, &new_pid);
    let after = client::full_state(&f.state_dir()).unwrap();
    let binding = &after.session_liveness()[&lead];
    assert_eq!(
        binding.process.pid,
        std::process::id(),
        "resume kept the old process"
    );
    assert_eq!(binding.status, LivenessStatus::Alive);
    assert_eq!(
        after.leases().get("old-lease").map(|lease| &lease.status),
        Some(if poll_first { &Completed } else { &Invalidated })
    );
    assert_eq!(after.leases().get("peer-lease"), Some(peer));
    let retry = admit("old-lease", &lead, "a.txt");
    assert!(retry.replayed);
    assert_eq!(retry.lease_valid, Some(false));
    assert!(lists(&f.bobs_briefing(), &lead));
    admit("new-lease", &lead, "a.txt");
    let renewed = f.status().0;
    f.hook_with_pid(&resume, &new_pid);
    assert_eq!(f.status().0.leases(), renewed.leases());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn hooked_host(f: &Fixture, name: &str, vendor: &str, extra: &[&str], event: &Value) -> Child {
    let bin = f.base.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let copy = bin.join(name);
    support::link_program(&std::env::current_exe().unwrap(), &copy);
    let file = f.base.join(format!("{name}.json"));
    fs::write(&file, event.to_string()).unwrap();
    let hook = support::hook_command(&f.state_dir(), vendor, "work", &f.root(), extra);
    let mut host = Process::new(&copy);
    for (key, value) in hook.get_envs() {
        match value {
            Some(value) => host.env(key, value),
            None => host.env_remove(key),
        };
    }
    let mut argv = match name {
        "antigravity" => vec!["/bin/sh", "-c", "\"$@\"; exit $?", "sh"],
        _ => Vec::new(),
    };
    argv.push(hook.get_program().to_str().unwrap());
    argv.extend(hook.get_args().map(|arg| arg.to_str().unwrap()));
    host.env_remove("LANGSPAN_TEST_HOST_PID")
        .env("LANGSPAN_STAND_IN_HOOK", json!(argv).to_string())
        .env("LANGSPAN_STAND_IN_EVENT", &file)
        .args(["--ignored", "--exact"])
        .arg(fixture_name::exact(module_path!(), "stand_in_host"))
        .stdin(Stdio::piped());
    support::spawn_started(&mut host)
}

#[test]
#[ignore = "runs as the stand-in host of a_headless_session_ends_with_its_host"]
fn stand_in_host() {
    let (Ok(argv), Ok(event)) = (
        std::env::var("LANGSPAN_STAND_IN_HOOK"),
        std::env::var("LANGSPAN_STAND_IN_EVENT"),
    ) else {
        return;
    };
    support::say_started();
    let argv: Vec<String> = serde_json::from_str(&argv).unwrap();
    let ran = Process::new(&argv[0])
        .args(&argv[1..])
        .stdin(fs::File::open(&event).unwrap())
        .stdout(Stdio::null())
        .stderr(fs::File::create(format!("{event}.err")).unwrap())
        .status()
        .unwrap();
    assert!(ran.success());
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_headless_session_ends_with_its_host(
    name: &str,
    vendor: &str,
    extra: &[&str],
    event: fn(&str, &str) -> Value,
) {
    let f = Fixture::new();
    for args in [
        &["init", "-q"][..],
        &["add", "."],
        &["commit", "-qm", "start"],
    ] {
        support::git(&f.root(), args);
    }
    f.prompt(BOB, "Take over what the other session left");
    let bob = format!("claude-code.{BOB}");
    let root = f.root().to_str().unwrap().to_owned();
    let args = |phase: &'static str| {
        let mut args = extra.to_vec();
        if vendor == "antigravity" {
            args.extend(["--event", phase]);
        }
        args
    };
    let start = event(&root, "SessionStart");
    let mut host = hooked_host(&f, name, vendor, &args("SessionStart"), &start);
    let adopt = |id: &str, from: &str| {
        f.call(
            id,
            Command::Adopt {
                session_id: bob.clone(),
                from: from.into(),
                same_task: false,
            },
        )
        .outcome
    };
    let session = support::wait_for("hook process binding", Duration::from_secs(20), || {
        let (state, _) = f.status();
        let bound = state.session_liveness().iter().find(|(id, liveness)| {
            **id != bob
                && liveness.process.pid == host.id()
                && liveness.status == LivenessStatus::Alive
                && state.sessions().contains_key(*id)
        });
        bound.map(|(id, _)| id.clone()).ok_or_else(|| {
            let hook = fs::read_to_string(f.base.join(format!("{name}.json.err")));
            let live = state.session_liveness();
            format!(
                "{name} started, but its hook bound no session: {live:?}; the hook said {hook:?}"
            )
        })
    });
    let admit = |id: &str, owner: &str| {
        let paths = vec!["a.txt".into()];
        let ttl_ms = 60_000;
        let session_id = owner.into();
        f.call(
            id,
            Command::Admit {
                session_id,
                paths,
                ttl_ms,
            },
        )
        .outcome
    };
    for (phase, wanted) in [("PreToolUse", "admitted"), ("PostToolUse", "observed")] {
        if phase == "PostToolUse" {
            fs::write(f.root().join("a.txt"), "goodbye\n").unwrap();
        }
        let mut hook =
            support::hook_command(&f.state_dir(), vendor, "work", &f.root(), &args(phase));
        let output = support::hook_output(&mut hook, &event(&root, phase));
        let stderr = String::from_utf8(output.stderr).unwrap();
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        assert!(
            line["coverage"].as_str().unwrap().starts_with(wanted),
            "{name} {phase}: {stderr}"
        );
    }
    let leased = Instant::now();
    let held = admit("held", &session);
    assert!(matches!(held, Outcome::Admitted { .. }), "{held:?}");
    let early = admit("bob-early", &bob);
    assert!(!matches!(early, Outcome::Admitted { .. }), "{early:?}");
    assert!(
        matches!(adopt("early", &session), Outcome::Error { ref code, .. } if code == "session_live")
    );
    drop(host.stdin.take());
    assert!(host.wait().unwrap().success());
    support::wait_for("headless host exit", Duration::from_secs(20), || {
        let status = f.status().0.session_liveness()[&session].status;
        (status == LivenessStatus::Exited)
            .then_some(())
            .ok_or_else(|| format!("{name}: {status:?}"))
    });
    let ended = |event: &Event| matches!(event, Event::SessionEnded { session_id, .. } if *session_id == session);
    assert_eq!(f.recorded(ended), 1, "{name}: the session was not ended");
    let leases = client::full_state(&f.state_dir()).unwrap().leases().clone();
    assert_eq!(
        leases.get("held").map(|lease| &lease.status),
        Some(&langspan_core::LeaseStatus::Completed),
        "{leases:?}"
    );
    let late = admit("bob-late", &bob);
    assert!(matches!(late, Outcome::Admitted { .. }), "{name}: {late:?}");
    assert!(
        leased.elapsed() < Duration::from_secs(60),
        "the lease lapsed first"
    );
    let cli = |args: &[&str]| -> Value {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(f.state_dir())
            .args(args)
            .args(["--session", &bob, "--root", &root, "--json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{name} {args:?}: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let report = cli(&["adopt", &session, "--request-id", "late"]);
    assert_eq!(report["paths"], json!(["a.txt"]), "{name}: {report}");
    let mine = cli(&["status", "--mine"]);
    let owned = |file: &Value| file["path"] == "a.txt" && file["owner"] == "mine";
    assert!(
        mine["files"].as_array().unwrap().iter().any(owned),
        "{name}: {mine}"
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_headless_antigravity_session_ends_when_its_host_exits() {
    a_headless_session_ends_with_its_host("antigravity", "antigravity", &[], |root, phase| {
        let text = match phase {
            "SessionStart" => {
                include_str!("../../fixtures/antigravity-constructed/session-start.json")
            }
            "PreToolUse" => include_str!("../../fixtures/antigravity-constructed/pre-replace.json"),
            _ => include_str!("../../fixtures/antigravity-constructed/post-replace.json"),
        };
        serde_json::from_str(&text.replace("/work/demo", root)).unwrap()
    });
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_headless_claude_code_or_grok_session_ends_when_its_host_exits() {
    for (name, extra) in [
        ("claude", &[][..]),
        ("grok-1.0.104", &["--caller", "grok"][..]),
        ("grok-native", &["--caller", "grok"][..]),
    ] {
        a_headless_session_ends_with_its_host(name, "claude-code", extra, |root, phase| {
            let path = format!("{root}/a.txt");
            let mut event = json!({"session_id": ALICE, "cwd": root, "hook_event_name": phase});
            match phase {
                "SessionStart" => event["source"] = json!("startup"),
                _ => {
                    event["tool_name"] = json!("Edit");
                    event["tool_use_id"] = json!("edit-1");
                    event["tool_input"] =
                        json!({"file_path": path, "old_string": "hello", "new_string": "goodbye"});
                }
            }
            if phase == "PostToolUse" {
                event["tool_response"] = json!({"filePath": path, "EditsApplied": {}});
            }
            event
        });
    }
}

#[test]
fn a_probe_of_another_users_process_is_recorded_as_unknown() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let f = Fixture::new();
    let alice = format!("claude-code.{ALICE}");
    f.prompt(ALICE, "Trace the upload failure");
    let response = f.call(
        "theirs",
        Command::ObserveSessionLiveness {
            session_id: alice.clone(),
            process: super::the_first_process(),
            status: LivenessStatus::Alive,
        },
    );
    assert!(
        matches!(&response.outcome, Outcome::SessionLiveness { liveness }
            if liveness.status == LivenessStatus::Unknown),
        "{:?}",
        response.outcome
    );
    let (state, _) = f.status();
    assert_eq!(
        state.session_liveness()[&alice].status,
        LivenessStatus::Unknown
    );
    f.prompt(BOB, "Fix the upload handler");
    assert!(lists(&f.bobs_briefing(), &alice));
    let resumed = f.call(
        "theirs-resumed",
        Command::SessionResume {
            session_id: alice.clone(),
            process: state.session_liveness()[&alice].process.clone(),
            exited: None,
        },
    );
    assert!(
        matches!(&resumed.outcome, Outcome::SessionLiveness { liveness }
            if liveness.status == LivenessStatus::Unknown),
        "{:?}",
        resumed.outcome
    );
}

#[test]
fn status_shows_the_last_hook_age_and_the_probe_per_session() {
    let f = Fixture::new();
    f.prompt(ALICE, "Trace the upload failure");
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["status", "--state-dir"])
        .arg(f.state_dir())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("Last hook run: "), "{text}");
    assert!(!text.contains("none recorded"), "{text}");
    let json = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["status", "--json", "--state-dir"])
        .arg(f.state_dir())
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert!(
        reply["outcome"]["summary"]["last_hook_age_ms"][format!("claude-code.{ALICE}")].is_u64(),
        "{reply}"
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_session_without_a_host_is_looked_up_once_and_at_each_start() {
    let f = Fixture::new();
    let alice = format!("claude-code.{ALICE}");
    let mut host = Process::new("cat").stdin(Stdio::piped()).spawn().unwrap();
    let pid = host.id().to_string();
    let run = |mut event: Value, pid: &str| {
        event["session_id"] = json!(ALICE);
        event["cwd"] = json!(f.root());
        f.hook_with_pid(&event, pid);
        f.status().0.session_liveness().get(&alice).cloned()
    };
    let read = |call: &str, pid: &str| {
        let event = json!({
            "hook_event_name": "PostToolUse", "tool_name": "Read", "tool_use_id": call,
            "tool_input": {"file_path": f.root().join("a.txt")}, "tool_response": {"type": "text"},
        });
        run(event, pid)
    };
    assert_eq!(read("first", ""), None);
    assert_eq!(
        read("second", &pid),
        None,
        "the process table was read again"
    );
    let start = json!({"hook_event_name": "SessionStart", "source": "startup"});
    let bound = run(start, &pid).expect("a start looks again");
    assert_eq!(bound.process.pid, host.id());
    assert_eq!(
        bound.process,
        langspan::process::identify(host.id()).unwrap()
    );

    host.kill().unwrap();
    host.wait().unwrap();
    support::wait_for("observed exit", Duration::from_secs(20), || {
        let status = f.status().0.session_liveness()[&alice].status;
        (status == LivenessStatus::Exited)
            .then_some(())
            .ok_or_else(|| format!("{status:?}"))
    });
    read("outlived-its-host", "");
    let mut next = Process::new("cat").stdin(Stdio::piped()).spawn().unwrap();
    let again = read("third", &next.id().to_string()).unwrap();
    assert_eq!(again.process.pid, next.id(), "a session that had a host");
    assert_eq!(again.status, LivenessStatus::Alive);
    f.prompt(BOB, "Fix the upload handler");
    let adopt = Command::Adopt {
        session_id: format!("claude-code.{BOB}"),
        from: alice.clone(),
        same_task: false,
    };
    let refused = f.call("adopt-live", adopt).outcome;
    assert!(
        matches!(&refused, Outcome::Error { code, .. } if code == "session_live"),
        "{refused:?}"
    );
    next.kill().unwrap();
    next.wait().unwrap();
}

#[test]
fn a_hook_of_a_known_session_commits_only_what_it_reports() {
    let f = Fixture::new();
    support::git(&f.root(), &["init", "-q"]);
    let alice = format!("claude-code.{ALICE}");
    let hook = |event: &str, tool: &str, call: &str| {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &f.base)
            .env_remove("CLAUDE_CONFIG_DIR")
            .args(["hook", "claude-code", "--state-dir"])
            .arg(f.state_dir())
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_HOST_PID", "");
        let event = json!({
            "session_id": ALICE, "cwd": f.root(), "hook_event_name": event,
            "tool_name": tool, "tool_use_id": call,
            "tool_input": {"file_path": f.root().join("a.txt"), "old_string": "hello", "new_string": "hello"},
            "tool_response": {"type": "text"},
        });
        let output = support::hook_output(&mut command, &event);
        let told = String::from_utf8(output.stderr).unwrap();
        let told: Value = serde_json::from_str(told.lines().last().unwrap()).unwrap();
        told["coverage"].as_str().unwrap().to_owned()
    };
    let written = || -> Vec<String> {
        let database = rusqlite::Connection::open(f.state_dir().join("state.sqlite3")).unwrap();
        let mut receipts = database
            .prepare(
                "SELECT json_extract(command_json, '$.op') FROM receipts
                 WHERE json_extract(command_json, '$.op') NOT IN ('observe_scan', 'session_seen')
                 ORDER BY rowid",
            )
            .unwrap();
        let ops = receipts.query_map([], |row| row.get(0)).unwrap();
        ops.map(Result::unwrap).collect()
    };
    hook("PostToolUse", "Read", "first");
    let before = written().len();
    hook("PostToolUse", "Read", "second");
    assert_eq!(written()[before..], ["observe_source"]);
    let before = written().len();
    assert_eq!(hook("PreToolUse", "Edit", "edit"), "admitted");
    hook("PostToolUse", "Edit", "edit");
    assert_eq!(
        written()[before..],
        ["admit_tool", "observe_tool"],
        "one flush before an edit and one after it"
    );
    let reported = |event: &Event| {
        matches!(event, Event::LeaseCompleted { .. })
            || matches!(event, Event::SourceObserved { files, origin, .. }
                if *origin == langspan_core::SourceOrigin::Write && files[0].path == "a.txt")
    };
    assert_eq!(
        f.recorded(reported),
        2,
        "the version written, and the admission over"
    );

    f.call(
        "end",
        Command::SessionEnd {
            session_id: alice.clone(),
        },
    );
    assert!(f.status().0.activity()[&alice].ended);
    hook("PostToolUse", "Read", "resumed");
    assert!(!f.status().0.activity()[&alice].ended);
}

/// A hook looks its host up only for a session the coordinator sees no
/// running process for. A session first seen in the middle of its work is
/// bound by that hook; the next ones add nothing, and the coordinator alone
/// notices the exit. A restarted coordinator is told the process once more.
#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_session_first_seen_mid_way_is_bound_once_and_its_exit_is_still_noticed() {
    let mut f = Fixture::new();
    let alice = format!("claude-code.{ALICE}");
    let mut host = Process::new("cat").stdin(Stdio::piped()).spawn().unwrap();
    let other = std::process::id().to_string();
    let read = |f: &Fixture, call: &str, pid: &str| {
        f.hook_with_pid(
            &json!({
                "session_id": ALICE, "cwd": f.root(), "hook_event_name": "PostToolUse",
                "tool_name": "Read", "tool_use_id": call,
                "tool_input": {"file_path": f.root().join("a.txt")},
                "tool_response": {"type": "text"},
            }),
            pid,
        );
        f.status().0.session_liveness()[&alice].clone()
    };
    let observed = |f: &Fixture| {
        f.recorded(|event| {
            matches!(event, Event::SessionLivenessObserved { liveness } if liveness.session_id == alice)
        })
    };
    let bound = read(&f, "first", &host.id().to_string());
    assert_eq!(bound.process.pid, host.id());
    assert_eq!(bound.status, LivenessStatus::Alive);
    assert_eq!(read(&f, "second", &other), bound);
    assert_eq!(observed(&f), 1);
    let receipts = |f: &Fixture| -> i64 {
        rusqlite::Connection::open(f.state_dir().join("state.sqlite3"))
            .unwrap()
            .query_row(
                "SELECT count(*) FROM receipts WHERE outcome_json LIKE '%process_identity_mismatch%'",
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(receipts(&f), 0, "a watched session's host was looked up");

    let mut daemon = f.child.take().unwrap();
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    f.start(true);
    let again = read(&f, "third", &host.id().to_string());
    assert_eq!(again.process, bound.process);
    assert_eq!(again.status, LivenessStatus::Alive);
    assert!(again.generation > bound.generation);

    host.kill().unwrap();
    host.wait().unwrap();
    support::wait_for("observed exit", Duration::from_secs(20), || {
        let status = f.status().0.session_liveness()[&alice].status;
        (status == LivenessStatus::Exited)
            .then_some(())
            .ok_or_else(|| format!("{status:?}"))
    });
}
