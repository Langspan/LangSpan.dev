#![cfg(unix)]

use std::{fs, process::Command, time::Duration};

mod support;
#[allow(dead_code)]
#[path = "support/tui_grid.rs"]
mod tui_grid;

#[test]
#[ignore = "leads the real binary's terminal session"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected stand-in {role}"));
}

#[test]
fn rt_dialog_slash_enter() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        let root = support::scratch_dir("rt-dialog");
        let home = root.join("home");
        let repo = root.join("repo");
        let bin = root.join("bin");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&repo).unwrap();
        support::git(&repo, &["init", "--quiet"]);
        support::fake_services(&bin);
        for host in ["claude", "codex", "grok", "agy"] {
            support::write_executable(bin.join(host), "#!/bin/sh\nexit 0\n");
        }
        let mut command = Command::new(support::langspan_executable());
        support::in_home(&mut command, &home)
            .current_dir(&repo)
            .env("GROK_HOME", home.join(".grok"))
            .env("LANGSPAN_STATE_DIR", support::socket_fits(root.join("st")))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("TERM", "xterm-256color")
            .env("PATH", support::launch_path(&bin));
        let mut grid = tui_grid::Grid::open(&command, rows, cols);
        grid.until("first screen", |s| s.contains("? for shortcuts"));
        if !grid.parser.screen().contents().contains("Connect them?") {
            grid.session.send(b"test goal\r");
            grid.see("Start a swarm on \"test goal\"?");
        }
        grid.session.send(b"/quit\r");
        assert!(
            !grid.session.pump(Duration::from_secs(5)),
            "/quit did not exit"
        );
        assert!(grid.session.child.child().wait().unwrap().success());
        for dir in [".claude", ".codex", ".grok", ".gemini"] {
            assert!(!home.join(dir).exists(), "unexpected configuration in {dir}");
        }
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn rt_grok_path() {
    let root = support::scratch_dir("rt-grok");
    let home = root.join("home");
    let repo = root.join("repo");
    let bin = root.join("bin");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&repo).unwrap();
    support::git(&repo, &["init", "--quiet"]);
    support::fake_services(&bin);
    support::write_executable(
        bin.join("launchctl"),
        include_bytes!("../docs/assets/recordings/launchctl.sh"),
    );
    for host in ["claude", "codex", "grok", "agy"] {
        support::write_executable(bin.join(host), "#!/bin/sh\nexit 0\n");
    }
    for (rows, cols) in [(24, 80), (40, 120), (15, 60)] {
        let mut command = Command::new(support::langspan_executable());
        command
            .current_dir(&repo)
            .env("HOME", &home)
            .env("LANGSPAN_STATE_DIR", support::socket_fits(root.join("st")))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("TERM", "xterm-256color")
            .env("PATH", support::launch_path(&bin));
        let mut tui = tui_grid::Grid::open(&command, rows, cols);
        tui.see("Say what you want built, or / for commands");
        tui.session.send(b"build a calendar\r");
        tui.see("Start a swarm on \"build a calendar\"?");
        let found = tui.parser.screen().contents();
        drop(tui);

        command.arg("setup");
        let mut cli = support::terminal::Session::lead_as("session", &command, true, rows, cols);
        cli.send(b"n\n");
        assert!(!cli.pump(Duration::from_secs(15)), "setup did not exit");
        let plan = cli.flat();
        assert!(cli.child.child().wait().unwrap().success(), "{plan}");
        assert!(
            ["Claude Code", "Codex", "Grok Build", "Antigravity"]
                .iter()
                .all(|host| found.contains(host))
                && plan.contains(".grok/hooks/langspan.json would be created"),
            "{cols}x{rows}\n{found}\n{plan}"
        );
        assert!(!home.join(".grok").exists());
    }
    fs::remove_dir_all(root).unwrap();
}
