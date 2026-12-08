use super::*;
use langspan::protocol::read_frame;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc;
use support::Owned;

const EXIT_BOUND: Duration = Duration::from_secs(5);

fn user_hook(w: &World, event: Value, watch: bool) -> Owned {
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
    cmd.env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["hook", "claude-code", "--state-dir"])
        .arg(w.base.join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if watch {
        cmd.args(["--mode", "between-steps"]);
    }
    let mut child = Owned::spawn(&mut cmd);
    child
        .child()
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    child
}

fn lifecycle(w: &World, event: Value) -> Value {
    let output = user_hook(w, event, false).wait_with_output();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stderr).unwrap()
}

fn next_open_poll(w: &World, event: &Value) -> mpsc::Receiver<Value> {
    let socket = w.base.join("state/daemon.sock");
    let real = socket.with_file_name("real.sock");
    fs::rename(&socket, &real).unwrap();
    let proxy = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let (ready, observed) = mpsc::channel();
    let prompt = event["prompt_id"].clone();
    std::thread::spawn(move || {
        for stream in proxy.incoming() {
            let mut stream = stream.unwrap();
            let frame = read_frame(&stream).unwrap();
            let request: Value = serde_json::from_slice(&frame).unwrap();
            let mut daemon = UnixStream::connect(&real).unwrap();
            daemon.write_all(&frame).unwrap();
            let reply = read_frame(&daemon).unwrap();
            let open = request["command"]["op"] == "between_steps"
                && request["command"]["prompt_id"] == prompt
                && serde_json::from_slice::<Value>(&reply).unwrap()["outcome"]["open"] == true;
            if open {
                fs::rename(&real, &socket).unwrap();
            }
            stream.write_all(&reply).unwrap();
            if open {
                ready
                    .send(request["command"]["session_id"].clone())
                    .unwrap();
                return;
            }
        }
    });
    observed
}

fn watching(w: &World, event: Value) -> (Owned, Value) {
    let observed = next_open_poll(w, &event);
    let watcher = user_hook(w, event, true);
    let session = observed
        .recv_timeout(WAIT)
        .expect("watcher received its first open poll");
    (watcher, session)
}

fn quiet_exit(mut watcher: Owned) {
    support::wait_until("watcher to exit quietly", EXIT_BOUND, || {
        watcher.child().try_wait().unwrap().is_some()
    });
    let output = watcher.wait_with_output();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let log: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(log["event"], "langspan_between_steps");
}

fn second_repository(w: &World) -> PathBuf {
    lifecycle(w, prompt_event_for(&w.work(), "alice", "first"));
    let other = w.base.join("other");
    fs::create_dir(&other).unwrap();
    git(&other, &["init", "--quiet"]);
    other
}

#[test]
fn stop_ends_a_waiting_user_watcher_in_a_derived_workspace() {
    let w = World::new();
    let other = second_repository(&w);
    let turn = prompt_event_for(&other, "alice", "second");
    lifecycle(&w, turn.clone());
    let (watcher, polled) = watching(&w, turn);
    assert_eq!(
        lifecycle(&w, stop_event(&other, "alice", "second"))["coverage"],
        "stopped"
    );
    quiet_exit(watcher);
    assert!(w.events().iter().any(|e| {
        e["type"] == "session_stopped"
            && e["session_id"] == polled
            && e["session_id"]
                .as_str()
                .unwrap()
                .starts_with("claude-code.alice.w")
    }));
}

#[test]
fn stop_after_changing_repository_ends_the_original_watcher() {
    let w = World::new();
    let other = second_repository(&w);
    let (watcher, _) = watching(&w, prompt_event_for(&w.work(), "alice", "first"));
    lifecycle(&w, stop_event(&other, "alice", "first"));
    quiet_exit(watcher);
}

#[test]
fn successive_prompts_keep_one_watcher_even_after_an_interrupted_turn() {
    let w = World::new();
    let mut previous = None;
    for number in 1..=4 {
        let turn = prompt_event_for(&w.work(), "alice", &format!("p{number}"));
        lifecycle(&w, turn.clone());
        let (mut current, _) = watching(&w, turn.clone());
        if let Some(old) = previous {
            quiet_exit(old);
        }
        let duplicates: Vec<_> = (0..3).map(|_| user_hook(&w, turn.clone(), true)).collect();
        for duplicate in duplicates {
            quiet_exit(duplicate);
        }
        assert!(current.child().try_wait().unwrap().is_none());
        if number == 2 {
            assert_eq!(
                lifecycle(&w, stop_event(&w.work(), "alice", "p2"))["coverage"],
                "stopped"
            );
        }
        previous = Some(current);
    }
    assert_eq!(
        lifecycle(&w, stop_event(&w.work(), "alice", "p4"))["coverage"],
        "stopped"
    );
    quiet_exit(previous.unwrap());
}

#[test]
fn a_watcher_can_poll_before_its_companion_prompt_hook() {
    let w = World::new();
    lifecycle(&w, prompt_event_for(&w.work(), "alice", "previous"));
    let turn = prompt_event_for(&w.work(), "alice", "next");
    let (watcher, session) = watching(&w, turn.clone());
    assert_eq!(session, "claude-code.alice");
    lifecycle(&w, turn.clone());
    assert_eq!(
        next_open_poll(&w, &turn).recv_timeout(EXIT_BOUND).unwrap(),
        session
    );
    lifecycle(&w, stop_event(&w.work(), "alice", "next"));
    quiet_exit(watcher);
}

#[test]
fn watchers_without_prompt_ids_hand_off_across_turns() {
    let w = World::new();
    lifecycle(&w, prompt_event_for(&w.work(), "alice", "previous"));
    let turn = prompt_event(&w.work(), "alice");
    let (first, session) = watching(&w, turn.clone());
    lifecycle(&w, turn.clone());
    assert_eq!(
        next_open_poll(&w, &turn).recv_timeout(EXIT_BOUND).unwrap(),
        session
    );
    let next = user_hook(&w, turn.clone(), true);
    lifecycle(&w, turn.clone());
    quiet_exit(first);
    assert_eq!(
        next_open_poll(&w, &turn).recv_timeout(EXIT_BOUND).unwrap(),
        session
    );
    lifecycle(
        &w,
        json!({"cwd": w.work(), "session_id": "alice", "hook_event_name": "Stop"}),
    );
    quiet_exit(next);
}
