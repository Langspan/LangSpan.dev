#![cfg(unix)]

mod support;

use std::{fs, process::Command, time::Duration};
use support::terminal;

#[test]
#[ignore]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected role {role}"));
}

fn see(session: &mut terminal::Session, screen: &mut vt100::Parser, needle: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !screen.screen().contents().contains(needle) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !left.is_zero() && terminal::readable(&session.master, left),
            "waiting for {needle}: {}",
            screen.screen().contents()
        );
        let bytes = terminal::read_chunk(&mut session.master)
            .unwrap_or_else(|| panic!("exited before {needle}: {}", screen.screen().contents()));
        screen.process(&bytes);
    }
}

#[test]
fn rt_swarm_enter_exits() {
    let base = support::scratch_dir("rte");
    let repo = base.join("repo");
    let bin = base.join("bin");
    let home = base.join("home");
    for path in [&repo, &bin, &home] {
        fs::create_dir(path).unwrap();
    }
    support::git_fixed_date(&repo, &["init", "-q"]);
    support::git_fixed_date(&repo, &["commit", "--allow-empty", "-qm", "init"]);
    for host in ["claude", "codex", "grok", "agy"] {
        support::write_executable(bin.join(host), "#!/bin/sh\necho 1.0.0\n");
    }
    support::write_executable(bin.join("tmux"), "#!/bin/sh\necho 'tmux 3.4'\n");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    cmd.args(["swarm", "view"])
        .current_dir(&repo)
        .env("TERM", "xterm-256color")
        .env("HOME", &home)
        .env("PATH", support::launch_path(&bin))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_DIR", support::socket_fits(base.join("s")));
    for (rows, cols) in [(24, 80), (40, 120), (15, 60)] {
        exercise_picker(&cmd, rows, cols);
    }
    fs::remove_dir_all(base).unwrap();
}

fn exercise_picker(cmd: &Command, rows: u16, cols: u16) {
    let mut session = terminal::Session::lead_as("session", cmd, true, rows, cols);
    let mut screen = vt100::Parser::new(rows, cols, 0);
    see(&mut session, &mut screen, "Swarm control");
    session.send(b"n");
    see(&mut session, &mut screen, "Lead: Claude Code");
    session.send(b"ship the feature\x1b[C ");
    see(&mut session, &mut screen, "Lead: Grok Build");
    session.send(b"\r");
    see(&mut session, &mut screen, "--grok yes");
    assert!(screen.screen().alternate_screen());
    assert!(!screen.screen().contents().contains("claude-code"));
    session.send(b" ");
    see(&mut session, &mut screen, "Lead: Claude Code");
    session.send(b"q");
    assert!(
        !session.pump(Duration::from_secs(10)),
        "picker did not quit"
    );
    assert!(session.child.child().wait().unwrap().success());
}
