#![cfg(unix)]

mod support;
#[path = "support/tui_grid.rs"]
mod tui_grid;

use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

#[test]
#[ignore]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected stand-in {role}"));
}

fn register_workspace(state: &Path, repo: &Path) -> String {
    use langspan_core::{Command as RequestCommand, Outcome, Request};
    let request = Request::new(
        "register-repo",
        RequestCommand::WorkspaceRegister {
            workspace_id: "shop".into(),
            root: repo.canonicalize().unwrap().to_string_lossy().into_owned(),
        },
    );
    match langspan::ipc::client::call(state, &request)
        .unwrap()
        .outcome
    {
        Outcome::Workspace { workspace } => workspace.workspace_id,
        other => panic!("expected a registered workspace, got {other:?}"),
    }
}

fn register_worker(state: &Path, workspace: &str, index: usize) {
    use langspan_core::{Command as RequestCommand, Outcome, Request};
    let host = ["claude-code", "codex", "grok", "antigravity"][index % 4];
    let request = Request::new(
        format!("register-worker-{index}"),
        RequestCommand::SessionRegister {
            workspace_id: workspace.to_owned(),
            session_id: format!("{host}.worker-{index}"),
            parent: None,
            headless: false,
        },
    );
    let reply = langspan::ipc::client::call(state, &request).unwrap();
    assert!(
        matches!(reply.outcome, Outcome::Session { .. }),
        "{reply:?}"
    );
}

#[test]
fn live_roster_scales_in_light_and_dark_terminals() {
    let root = support::scratch_dir("roster");
    let repo = root.join("shop");
    let state = support::socket_fits(root.join("st"));
    fs::create_dir(&repo).unwrap();
    support::git(&repo, &["init", "-q", "-b", "main"]);
    let mut daemon = Command::new(support::langspan_executable());
    support::in_home(&mut daemon, &root)
        .current_dir(&repo)
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(&state);
    let mut daemon = support::Owned::spawn(&mut daemon);
    support::daemon_started(&state, &mut daemon);
    let workspace = register_workspace(&state, &repo);
    for i in 0..20 {
        register_worker(&state, &workspace, i);
        let count = i + 1;
        if !matches!(count, 4 | 20) {
            continue;
        }
        for (rows, cols) in [(24, 80), (40, 120)] {
            for theme in ["0;15", "15;0"] {
                let mut cmd = Command::new(support::langspan_executable());
                support::in_home(&mut cmd, &root)
                    .current_dir(&repo)
                    .env("LANGSPAN_STATE_DIR", &state)
                    .env("LANGSPAN_AUTOSTART", "off")
                    .env("TERM", "xterm-256color")
                    .env("COLORFGBG", theme);
                let mut grid = tui_grid::Grid::open(&cmd, rows, cols);
                let left = format!("~/shop (main) · {count} agents · 0 conflicts prevented");
                grid.until("complete footer", |s| {
                    s.lines().last().is_some_and(|line| {
                        line.contains(&left) && line.trim_end().ends_with("? for shortcuts")
                    })
                });
                let lines: Vec<_> = grid.parser.screen().rows(0, cols).collect();
                assert_eq!(
                    lines[usize::from(rows - 1)].trim_end(),
                    format!(
                        "  {left:<pad$}? for shortcuts",
                        pad = usize::from(cols - 19)
                    )
                );
                let agents = &lines[usize::from(rows - 5)];
                if count == 4 {
                    for name in ["Claude Code", "Codex", "Grok Build", "Antigravity"] {
                        assert!(agents.contains(name), "{agents}");
                    }
                    assert_eq!(
                        agents.matches("working").count(),
                        if cols == 120 { 4 } else { 0 }
                    );
                } else {
                    assert_eq!(agents.trim(), "● 20 working · /status for each");
                    grid.session.send(b"/status\r");
                    grid.until("roster", |s| s.lines().any(|row| row.starts_with('●')));
                    let roster = |grid: &tui_grid::Grid| {
                        grid.parser
                            .screen()
                            .rows(0, cols)
                            .filter(|row| row.starts_with('●'))
                            .collect::<std::collections::BTreeSet<_>>()
                    };
                    let mut seen = roster(&grid);
                    grid.session.send(b"\x1b[6~");
                    if rows == 24 {
                        grid.until("next roster page", |s| {
                            s.lines()
                                .filter(|row| row.starts_with('●'))
                                .any(|row| !seen.contains(row))
                        });
                    }
                    seen.extend(roster(&grid));
                    assert_eq!(seen.len(), 20);
                }
            }
        }
    }
    drop(daemon);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn stopped_coordinator_replaces_and_restores_the_pinned_footer() {
    let root = support::scratch_dir("rt-status");
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    support::git(&repo, &["init", "-q", "-b", "main"]);
    let state = support::socket_fits(root.join("st"));
    let command = || {
        let mut cmd = Command::new(support::langspan_executable());
        support::in_home(&mut cmd, &root)
            .current_dir(&repo)
            .env("LANGSPAN_STATE_DIR", &state)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("TERM", "xterm-256color");
        cmd
    };
    let start = || {
        let mut daemon =
            support::Owned::spawn(command().arg("daemon").arg("--state-dir").arg(&state));
        support::daemon_started(&state, &mut daemon);
        daemon
    };
    let mut daemon = start();
    register_worker(&state, &register_workspace(&state, &repo), 0);
    let mut grid = tui_grid::Grid::open(&command(), 24, 80);
    grid.see("~/repo (main) · 1 agent · 0 conflicts prevented");
    daemon.stop();
    let killed = Instant::now();
    grid.see("background service stopped · /doctor");
    assert!(killed.elapsed() < Duration::from_secs(1));
    let screen = grid.parser.screen().contents();
    let footer = screen.lines().nth(23).unwrap();
    assert!(footer.contains("~/repo (main) · background service stopped · /doctor"));
    assert!(!footer.contains("agent") && !footer.contains("clear"));
    let _restarted = start();
    grid.see("no agents yet · 0 conflicts prevented");
    let screen = grid.parser.screen().contents();
    assert!(
        screen
            .lines()
            .nth(23)
            .unwrap()
            .contains("~/repo (main) · no agents yet")
    );
    drop(grid);
    drop(_restarted);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn four_and_twenty_agent_frames_use_the_first_tier_that_fits() {
    use langspan::tui::{App, State, fixtures, frame};
    for (count, width, height, agent_row) in [
        (
            4,
            80,
            24,
            "  ◐ Claude Code  ● Codex  ● Grok Build  ● Antigravity",
        ),
        (
            4,
            120,
            40,
            "  ◐ Claude Code waiting  ● Codex theme.css  ● Grok Build theme.css  ● Antigravity theme.css",
        ),
        (
            20,
            80,
            24,
            "  ● 12 working  ◐ 3 waiting  ✓ 5 done · /status for each",
        ),
        (
            20,
            120,
            40,
            "  ● 12 working  ◐ 3 waiting  ✓ 5 done · /status for each",
        ),
    ] {
        let workers = (0..count)
            .map(|at| {
                let state = match (count, at) {
                    (4, 0) | (20, 0..3) => State::Waiting,
                    (20, 15..20) => State::Settled,
                    _ => State::Moving,
                };
                let mut worker = fixtures::worker(at, 0, state, 0, 0);
                worker.name = ["Claude Code", "Codex", "Grok Build", "Antigravity"][at % 4];
                worker.file = "src/theme.css";
                worker
            })
            .collect();
        let mut app = App::default();
        app.fixture = 0;
        app.fixtures = vec![fixtures::fixture("scale", 0, 0, 0, workers)];
        app.location = "~/shop (main)".into();
        let rule = "─".repeat(usize::from(width - 2));
        let status = format!("  ~/shop (main) · {count} agents · 0 conflicts prevented");
        let expected = format!(
            "{}{agent_row}\n╭{rule}╮\n│ > {:<pad$}│\n╰{rule}╯\n{status:<left$}? for shortcuts\n",
            "\n".repeat(usize::from(height - 5)),
            "Type / for commands",
            pad = usize::from(width - 5),
            left = usize::from(width - 17)
        );
        assert_eq!(frame(&app, width, height), expected);
    }
}
