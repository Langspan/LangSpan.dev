#![cfg(unix)]

use std::{fs, path::Path, process::Command, time::Duration};
use support::terminal;

#[path = "redteam_cli_tui/journeys.rs"]
mod journeys;
mod support;
#[expect(dead_code, reason = "the TUI matrix runs the shared grid's snapshot checks")]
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
    with_picker(|cmd, _| {
        for (rows, cols) in SIZES {
            exercise_picker(cmd, rows, cols);
        }
    });
}

const SIZES: [(u16, u16); 3] = [(24, 80), (40, 120), (15, 60)];

fn with_picker(exercise: fn(&Command, &Path)) {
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
    exercise(&cmd, &base);
    fs::remove_dir_all(base).unwrap();
}

fn exercise_picker(cmd: &Command, rows: u16, cols: u16) {
    let mut session = terminal::Session::lead_as("session", cmd, true, rows, cols);
    let mut screen = vt100::Parser::new(rows, cols, 0);
    see(&mut session, &mut screen, "Swarm control");
    session.send(b"n");
    see(&mut session, &mut screen, "Lead: Claude Code");
    session.send(b"\x1b[C   ");
    see(&mut session, &mut screen, "Lead: Grok Build");
    session.send(b"\r");
    see(&mut session, &mut screen, "--grok yes");
    assert!(screen.screen().alternate_screen());
    session.send(b" ");
    see(&mut session, &mut screen, "Lead: Claude Code");
    session.send(b"q");
    assert!(
        !session.pump(Duration::from_secs(10)),
        "picker did not quit"
    );
    assert!(session.child.child().wait().unwrap().success());
}

#[test]
fn rt_swarm_goal() {
    with_picker(|cmd, base| {
        let state = base.join("s");
        let private_cli = || {
            let mut cli = Command::new(cmd.get_program());
            cli.current_dir(base.join("repo"))
                .env_clear()
                .envs(cmd.get_envs().map(|(k, v)| (k, v.unwrap())));
            cli
        };
        let mut daemon = support::Owned::spawn(private_cli().arg("daemon"));
        support::daemon_started(&state, &mut daemon);
        let setup = private_cli()
            .args(["install", "--hosts", "claude-code", "--apply"])
            .output()
            .unwrap();
        assert!(
            setup.status.success(),
            "{}",
            String::from_utf8_lossy(&setup.stderr)
        );
        let capture = base.join("home/lead-argv");
        support::write_executable(
            base.join("bin/tmux"),
            r#"#!/bin/sh
case " $* " in
    *" -V "*) echo 'tmux 3.4';;
    *" new-session "*) echo "@1 %1 $PPID";;
    *" #{socket_path} "*) echo "$HOME/$2";;
    *" split-window "*) printf '%s\n' "$@" > "$HOME/lead-argv"; exit 1;;
esac
"#,
        );
        for (rows, cols) in SIZES {
            exercise_goal(cmd, rows, cols, &capture);
        }
    });
}

fn exercise_goal(cmd: &Command, rows: u16, cols: u16, capture: &Path) {
    let mut session = terminal::Session::lead_as("session", cmd, true, rows, cols);
    let mut screen = vt100::Parser::new(rows, cols, 0);
    see(&mut session, &mut screen, "Swarm control");
    session.send(b"n");
    see(&mut session, &mut screen, "Lead: Claude Code");
    session.send(b"ship the feature");
    see(&mut session, &mut screen, "ship the feature");
    assert!(screen.screen().contents().contains("Lead: Claude Code"));
    session.send(b"\x1b[C");
    see(&mut session, &mut screen, "Member 2: Claude Code");
    session.send(b"\r");
    assert!(
        !session.pump(Duration::from_secs(10)),
        "picker did not submit"
    );
    let args = fs::read_to_string(capture).unwrap_or_else(|e| panic!("{e}: {}", session.flat()));
    assert!(args.lines().any(|arg| arg == "ship the feature"), "{args}");
    fs::remove_file(capture).unwrap();
}
