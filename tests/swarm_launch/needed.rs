//! `swarm view --wait` brings a member's wait to where the person is.
use super::*;

#[test]
fn a_member_that_never_joins_reaches_the_person_and_is_told_once() {
    if !require_tmux() {
        return;
    }
    let mut f = Fixture::unstarted("state");
    let ahead = f.base.join("clock-ahead");
    f.start_daemon_in(
        Path::new(env!("CARGO_BIN_EXE_langspan")),
        &[("LANGSPAN_TEST_CLOCK_AHEAD", &ahead)],
    );
    f.install_hooks();
    fs::write(f.base.join("session-start.cmd"), ":").unwrap();
    let run = f.start(&[], &f.env()).unwrap();
    let program = langspan::install::quote(env!("CARGO_BIN_EXE_langspan"));
    let state = langspan::install::quote(f.state().to_str().unwrap());
    let view = format!("exec {program} swarm view --state-dir {state}");

    let now = said(watch(&f, &view));
    assert!(now.contains("Not joined yet: claude-1."), "{now}");
    assert!(!now.contains("No agent is waiting"), "{now}");

    let waiting = watch(&f, &format!("{view} --wait"));
    fs::write(&ahead, "21000").unwrap();
    let told = said(waiting);
    assert!(told.contains("claude-1 hasn't joined"), "{told}");
    assert!(told.contains("Go to claude-1: "), "{told}");
    let (_, again) = told.split_once("Keep watching: ").expect(&told);
    assert!(again.contains("--seen"), "{told}");

    let mut again = watch(&f, &format!("exec {}", again.trim()));
    support::holds_for("it is not told twice", Duration::from_secs(1), || {
        again.child().try_wait().unwrap().is_none()
    });
    swarm::stop_with(&f.state(), &f.workspace(), &f.env()).unwrap();
    let over = said(again);
    let endings = ["it was stopped", "Run ended: all_left"];
    assert!(endings.iter().any(|ending| over.contains(ending)), "{over}");
    assert!(!run.members.is_empty());
}

fn said(mut child: support::Owned) -> String {
    use std::io::Read;
    let mut text = String::new();
    let mut out = child.child().stdout.take().unwrap();
    out.read_to_string(&mut text).unwrap();
    text
}

fn watch(f: &Fixture, line: &str) -> support::Owned {
    let mut command = Process::new("/bin/sh");
    support::in_home(&mut command, &f.home())
        .current_dir(f.root())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_SWARM_VIEW_MS", "100")
        .args(["-c", line])
        .stdout(Stdio::piped());
    support::Owned::spawn(&mut command)
}

#[test]
fn a_tool_that_calls_itself_signed_out_still_starts_with_a_warning() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    fs::write(f.base.join("auth"), "{\n  \"loggedIn\": false\n}\n").unwrap();
    let launched = f.start(&[], &f.env()).unwrap();
    let warned = |notice: &String| notice.starts_with("Claude Code is not signed in.");
    assert!(
        launched.notices.iter().any(warned),
        "{:?}",
        launched.notices
    );
    assert!(f.live().is_some());
}

#[test]
fn a_wait_ends_when_the_swarms_tmux_was_killed() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&[], &f.env()).unwrap();
    f.tmux_text(&["kill-server"]);
    let program = langspan::install::quote(env!("CARGO_BIN_EXE_langspan"));
    let state = langspan::install::quote(f.state().to_str().unwrap());
    let id = &run.swarm_id;
    let over = said(watch(
        &f,
        &format!("exec {program} swarm view {id} --wait --state-dir {state}"),
    ));
    assert!(over.contains("its tmux was closed"), "{over}");
}

#[test]
fn a_wait_that_gets_no_answer_says_so_where_the_person_reads_it() {
    if !require_tmux() {
        return;
    }
    let mut f = Fixture::new();
    f.install_hooks();
    let run = f.start(&[], &f.env()).unwrap();
    drop(f.daemon.take());
    let program = langspan::install::quote(env!("CARGO_BIN_EXE_langspan"));
    let state = langspan::install::quote(f.state().to_str().unwrap());
    let id = &run.swarm_id;
    let line = format!(
        "LANGSPAN_TEST_AWAY_MS=1000 exec {program} swarm view {id} --wait --seen claude-1:told --state-dir {state}"
    );
    let mut quiet = watch(&f, &line);
    support::holds_for(
        "a short silence is no news",
        Duration::from_millis(400),
        || quiet.child().try_wait().unwrap().is_none(),
    );
    let blind = said(quiet);
    assert!(blind.contains("coordinator doesn't answer"), "{blind:?}");
    let (_, again) = blind.split_once("Keep watching: ").expect(&blind);
    assert!(again.contains("claude-1:told"), "{blind}");
    let again = format!("LANGSPAN_TEST_AWAY_MS=1000 exec {}", again.trim());
    let mut again = watch(&f, &again);
    support::holds_for("it is not told twice", Duration::from_secs(2), || {
        again.child().try_wait().unwrap().is_none()
    });
}
