#![cfg(unix)]

mod support;
#[allow(dead_code)]
#[path = "support/tui_grid.rs"]
mod tui_grid;

use std::{fs, process::Command};

#[test]
#[ignore = "leads a terminal session for the tests here"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected stand-in {role}"));
}

#[test]
fn rt_daemon_hint() {
    let root = support::scratch_dir("rt");
    let home = root.join("home");
    let repo = root.join("repo");
    let bin = root.join("bin");
    let state = support::socket_fits(root.join("my state"));
    for dir in [&home, &repo, &bin, &state] {
        support::private_dir(dir);
    }
    support::git(&repo, &["init", "-q"]);
    support::write_executable(bin.join("codex"), "#!/bin/sh\necho codex-test\n");
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .current_dir(&repo)
        .env("PATH", &bin)
        .env("LANGSPAN_STATE_DIR", &state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("TERM", "xterm-256color")
        .args(["swarm", "view"]);
    let argument = format!("--state-dir '{}'`", state.display());
    for (rows, cols) in [(24, 80), (40, 120), (15, 60)] {
        let mut grid = tui_grid::Grid::open(&command, rows, cols);
        grid.see("--state-dir");
        let screen = grid.parser.screen().contents();
        assert!(screen.contains(&argument), "{cols}x{rows}\n{screen}");
    }
    fs::remove_dir_all(root).unwrap();
}
