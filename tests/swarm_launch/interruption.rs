use super::*;
use std::os::unix::process::ExitStatusExt;

fn interrupt(f: &Fixture, checkpoint: &str, pane_waits_ms: &str, extra: &[&str]) {
    let real = f.base.join("tools/tmux");
    let wrapper = f.tmux_stub_path();
    support::write_executable(
        &wrapper,
        format!(
            r#"#!/bin/sh
if [ "$3" = set-option ] && [ "$7" = "{checkpoint}" ]; then
  if [ "$7" = @langspan-start ] && [ ! -e "{base}/first" ]; then
    printf '%s\n' "$6" > "{base}/first"
    exec "{tmux}" "$@"
  fi
  kill -KILL "$PPID"
  exit 1
fi
exec "{tmux}" "$@"
"#,
            base = f.base.display(),
            tmux = real.display()
        ),
    );
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let out = support::in_home(&mut cli, &f.home())
        .current_dir(f.root())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_SWARM_CALL_MS", "15000")
        .env("LANGSPAN_TEST_PANE_START_MS", pane_waits_ms)
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env_remove("LANGSPAN_SWARM")
        .env("TMUX_TMPDIR", f.base.join("t"))
        .arg("--state-dir")
        .arg(f.state())
        .args(["--json", "swarm", "start", "--lead", "claude-code"])
        .args(extra)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.signal(), Some(9), "{out:?}");
}

fn assert_cancelled(f: &Fixture, pane: &str) {
    support::wait_until("held pane exits", Duration::from_secs(20), || {
        f.tmux_text(&["display-message", "-p", "-t", pane, "#{pane_dead}"])
            .trim()
            == "1"
    });
    let text = f.tmux_text(&["capture-pane", "-pt", pane]);
    assert!(text.contains("cancelled this pane's startup"), "{text}");
}

#[test]
fn interrupted_before_started_leaves_a_visible_cancelled_pane() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    interrupt(&f, "main-pane-height", "1000", &[]);
    let swarm = f.live().unwrap();
    let member = &swarm.members[0];
    assert_eq!(member.state, SwarmMemberState::Reserved);
    assert!(member.pane.is_none());
    let control = &swarm.terminal.unwrap().control_pane;
    let panes = f.tmux_text(&["list-panes", "-a", "-F", "#{pane_id}"]);
    let held = panes.lines().find(|p| *p != control).unwrap();
    assert_cancelled(&f, held);
    assert!(f.claude_logs().is_empty());
}

#[test]
fn interrupted_after_started_rejects_stale_release_and_preserves_the_running_host() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    interrupt(&f, "@langspan-start", "5000", &["--with", "claude-code"]);
    let swarm = f.live().unwrap();
    let first = swarm.members[0].pane.as_ref().unwrap();
    let held = swarm.members[1].pane.as_ref().unwrap();
    assert_eq!(swarm.members[1].state, SwarmMemberState::Started);
    let permit = f.tmux_text(&[
        "show-options",
        "-pqv",
        "-t",
        &first.pane_id,
        "@langspan-start",
    ]);
    assert!(!permit.trim().is_empty());
    for target in [&first.pane_id, &held.pane_id] {
        f.tmux_text(&[
            "set-option",
            "-p",
            "-t",
            target,
            "@langspan-start",
            permit.trim(),
        ]);
    }
    let dead = ["display-message", "-p", "-t", &held.pane_id, "#{pane_dead}"];
    assert_eq!(f.tmux_text(&dead).trim(), "0", "it was still waiting");
    assert_cancelled(&f, &held.pane_id);
    f.tmux_text(&["send-keys", "-t", &first.pane_id, "heartbeat", "Enter"]);
    let beat = support::fixture_entered(&f.base, "heartbeat");
    assert_eq!(
        fs::read_to_string(beat).unwrap().trim(),
        first.pid.to_string()
    );
    assert_eq!(f.claude_logs().len(), 1);
}

#[test]
fn a_lost_started_reply_cancels_the_launch() {
    assert_start_reply_cancelled(false);
}

#[test]
fn a_started_reply_naming_another_pane_cancels_the_launch() {
    assert_start_reply_cancelled(true);
}

fn assert_start_reply_cancelled(wrong_pane: bool) {
    use langspan::protocol::{encode, read_frame};
    use std::{
        io::Write,
        os::unix::net::{UnixListener, UnixStream},
    };
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let socket = f.state().join("daemon.sock");
    let real = f.state().join("real.sock");
    fs::rename(&socket, &real).unwrap();
    let proxy = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let relay = std::thread::spawn(move || {
        for caller in proxy.incoming() {
            let mut caller = caller.unwrap();
            let Ok(request) = read_frame(&caller) else {
                continue;
            };
            let mut daemon = UnixStream::connect(&real).unwrap();
            daemon.write_all(&request).unwrap();
            let reply = read_frame(&daemon).unwrap();
            let request: langspan::protocol::Request = serde_json::from_slice(&request).unwrap();
            if matches!(
                request.command,
                Command::ObserveSwarm {
                    step: langspan_core::SwarmStep::Started { .. },
                    ..
                }
            ) {
                let mut reply: Value = serde_json::from_slice(&reply).unwrap();
                let member = &mut reply["outcome"]["swarm"]["members"][0];
                assert_eq!(member["state"], "started");
                fs::rename(&real, &socket).unwrap();
                if wrong_pane {
                    member["pane"]["pane_id"] = "%999".into();
                    caller.write_all(&encode(&reply).unwrap()).unwrap();
                }
                return;
            }
            caller.write_all(&reply).unwrap();
        }
    });
    let error = f.start(&[], &f.env()).unwrap_err().to_string();
    relay.join().unwrap();
    if wrong_pane {
        assert!(error.contains("did not acknowledge"), "{error}");
    } else {
        assert!(error.contains("coordination unavailable"), "{error}");
    }
    assert!(f.live().is_none());
    assert!(f.claude_logs().is_empty());
    assert!(!f.tmux(&["list-panes", "-a"]).status.success());
}

#[test]
fn heartbeat_writes_are_atomic_to_concurrent_readers() {
    use std::{
        io::Write,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Instant,
    };

    let f = Fixture::new();
    fs::write(f.base.join("session-start.cmd"), ":").unwrap();
    let mut cmd = Process::new(f.base.join("bin/claude"));
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut host = support::Owned::spawn(&mut cmd);
    let expected = host.id().to_string();
    let mut stdin = host.child().stdin.take().unwrap();
    let beat = f.base.join("heartbeat");

    for _ in 0..200 {
        let _ = fs::remove_file(&beat);
        stdin.write_all(b"heartbeat\n").unwrap();
        stdin.flush().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !beat.exists() {
            assert!(Instant::now() < deadline, "timed out waiting for heartbeat");
            std::thread::yield_now();
        }
        assert_eq!(fs::read_to_string(&beat).unwrap().trim(), expected);
    }

    let stop = Arc::new(AtomicBool::new(false));
    let reader_stop = Arc::clone(&stop);
    let reader_beat = beat.clone();
    let reader_expected = expected.clone();
    let reader = std::thread::spawn(move || {
        while !reader_stop.load(Ordering::Relaxed) {
            if let Ok(content) = fs::read_to_string(&reader_beat) {
                assert_eq!(content.trim(), reader_expected);
            }
            std::thread::yield_now();
        }
    });

    for _ in 0..100 {
        stdin.write_all(b"heartbeat\n").unwrap();
        stdin.flush().unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    reader.join().unwrap();

    stdin.write_all(b"exit\n").unwrap();
    drop(stdin);
    let status = host.wait_with_output().status;
    assert!(status.success(), "{status:?}");
}
