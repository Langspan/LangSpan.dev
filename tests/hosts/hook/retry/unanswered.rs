use super::*;
use rustix::process::{Pid, Signal, kill_process};
use std::os::unix::fs::OpenOptionsExt;

fn signal(f: &Fixture, signal: Signal) {
    let pid = Pid::from_raw(i32::try_from(f.daemon_pid()).unwrap()).unwrap();
    kill_process(pid, signal).unwrap();
}

fn unanswered_for(state: &std::path::Path, seconds: u64) {
    let marks = fs::read_dir(state.join("outages")).unwrap();
    let marks: Vec<_> = marks.map(|mark| mark.unwrap().path()).collect();
    assert!(!marks.is_empty());
    let since = std::time::SystemTime::now() - Duration::from_secs(seconds);
    for mark in marks {
        let mark = fs::File::options().write(true).open(mark).unwrap();
        mark.set_modified(since).unwrap();
    }
}

#[test]
fn an_edit_waits_for_a_hanging_coordinator_and_goes_through_after_30_s() {
    let mut f = Fixture::new();
    f.start(&[]);
    let edits = std::cell::Cell::new(0);
    let edit = |session, file| {
        edits.set(edits.get() + 1);
        let event = f.event(
            "PreToolUse",
            session,
            &format!("edit-{}", edits.get()),
            file,
        );
        f.hook_at(&event, &f.state_dir(), 200)
    };
    for outage in 0..2 {
        signal(&f, Signal::STOP);
        for (session, file) in [(ALICE, "a.txt"), (BOB, "b.txt"), (ALICE, "a.txt")] {
            let held = edit(session, file);
            assert_eq!(held.coverage, "denied_unanswered", "{outage}: {held:?}");
            held_back(&held.stdout);
        }
        let mut shell = f.event("PreToolUse", ALICE, &format!("shell-{outage}"), "a.txt");
        shell["tool_name"] = json!("Bash");
        shell["tool_input"] = json!({"command": "ls"});
        let shell = f.hook_at(&shell, &f.state_dir(), 200);
        assert!(!shell.stdout.contains("permissionDecision"), "{shell:?}");
        unanswered_for(&f.state_dir(), 31);
        for told in [true, false] {
            let through = edit(BOB, "b.txt");
            assert_eq!(through.coverage, "timeout", "{outage}: {through:?}");
            assert_eq!(added_context(&through.stdout).is_some(), told);
        }
        signal(&f, Signal::CONT);
        for (session, file) in [(ALICE, "a.txt"), (BOB, "b.txt")] {
            let checked =
                f.claude(&f.event("PreToolUse", session, &format!("back-{outage}"), file));
            assert_eq!(checked.coverage, "admitted", "{outage}: {checked:?}");
        }
    }
}

#[test]
fn an_edit_waits_for_a_coordinator_too_busy_to_take_a_connection() {
    let f = Fixture::new();
    drop(silent_coordinator(&f));
    let lock = f.state_dir().join("daemon.lock");
    let lock = fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(lock)
        .unwrap();
    lock.lock().unwrap();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let held = f.hook_at(&event, &f.state_dir(), 200);
    assert_eq!(held.coverage, "denied_unanswered", "{held:?}");
    held_back(&held.stdout);
    drop(lock);
    let through = answered(&event, &f.state_dir());
    assert_eq!(through.coverage, "unavailable", "{through:?}");
    allowed_uncoordinated(&through.stdout);
}

#[test]
fn an_edit_goes_through_when_the_coordinator_is_killed_while_it_waits() {
    let mut f = Fixture::new();
    f.start(&[]);
    signal(&f, Signal::STOP);
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let run = thread::scope(|scope| {
        let run = scope.spawn(|| f.hook_at(&event, &f.state_dir(), 4000));
        signal(&f, Signal::KILL);
        run.join().unwrap()
    });
    assert_eq!(run.coverage, "unavailable", "{run:?}");
    allowed_uncoordinated(&run.stdout);
}

#[test]
fn an_edit_always_answered_too_late_goes_through_after_30_s_whatever_else_is_answered() {
    let mut f = Fixture::new();
    f.start(&[]);
    let proxy = f.base.join("proxy");
    support::private_dir(&proxy);
    let _runs = support::held_daemon_lock(&proxy);
    let late = std::sync::atomic::AtomicBool::new(true);
    let edits = std::cell::Cell::new(0);
    let edit = |session, file| {
        edits.set(edits.get() + 1);
        let call = format!("edit-{}", edits.get());
        f.event("PreToolUse", session, &call, file)
    };
    let is_admitted = |session, file| {
        let run = answered(&edit(session, file), &proxy);
        assert_eq!(run.coverage, "admitted", "{run:?}");
    };
    let is_held = || {
        let run = f.hook_at(&edit(ALICE, "a.txt"), &proxy, 400);
        assert_eq!(run.coverage, "denied_unanswered", "{run:?}");
    };
    let goes_through = |told| {
        let run = f.hook_at(&edit(ALICE, "a.txt"), &proxy, 400);
        assert_eq!(run.coverage, "timeout", "{run:?}");
        assert_eq!(added_context(&run.stdout).is_some(), told, "{run:?}");
    };
    with_reader(
        &proxy,
        |request| {
            let hers = matches!(&request.command, Command::AdmitTool { session_id, .. }
                if session_id.ends_with(ALICE));
            if hers && late.load(std::sync::atomic::Ordering::Relaxed) {
                return Some(busy(request));
            }
            Some(client::call(&f.state_dir(), request).unwrap())
        },
        || {
            is_held();
            unanswered_for(&proxy, 20);
            is_admitted(BOB, "b.txt");
            is_held();
            unanswered_for(&proxy, 31);
            is_admitted(BOB, "b.txt");
            goes_through(true);
            goes_through(false);
            unanswered_for(&proxy, 3600);
            is_held();
            unanswered_for(&proxy, 31);
            late.store(false, std::sync::atomic::Ordering::Relaxed);
            is_admitted(ALICE, "a.txt");
            late.store(true, std::sync::atomic::Ordering::Relaxed);
            is_held();
        },
    );
}

#[test]
fn the_socket_a_killed_coordinator_left_is_gone_before_the_next_one_opens_its_store() {
    let mut f = Fixture::new();
    f.start(&[]);
    signal(&f, Signal::KILL);
    f.stop();
    let socket = f.state_dir().join("daemon.sock");
    assert!(socket.exists());
    let store = f.state_dir().join("state.sqlite3");
    fs::remove_file(&store).unwrap();
    fs::create_dir(&store).unwrap();
    let (code, _, error) = support::cli(&f.state_dir(), &["daemon"]);
    assert_ne!(code, 0, "{error}");
    assert!(!socket.exists());
}
