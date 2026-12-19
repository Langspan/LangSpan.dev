use super::{Story, fs_setup, support, tui};
mod clock {
    include!("clock.rs");
}
use crate::tui_grid::Grid;
use std::{fs, path::Path, process::Command, time::Duration};
use support::terminal;

impl Grid {
    fn snapshot(&self, name: &str, theme: &str) {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let lines: Vec<_> = screen.rows(0, cols).collect();
        let dialog = matches!(name, "onboarding" | "chooser");
        let status = if dialog {
            let last = usize::from(rows) - 1;
            assert!(lines[last].contains("Esc to go back"), "{lines:?}");
            assert!(lines[last - 1].starts_with('╰') && lines[last - 1].ends_with('╯'));
            let top = lines[..last]
                .iter()
                .rposition(|line| line.starts_with('╭'))
                .unwrap();
            assert!(
                lines[top..last]
                    .iter()
                    .all(|line| line.chars().count() == usize::from(cols))
            );
            assert!(
                lines[top + 1..last - 1]
                    .iter()
                    .all(|l| l.starts_with('│') && l.ends_with('│'))
            );
            assert!(
                !lines
                    .iter()
                    .any(|l| l.contains("│ > ") || l.contains("? for shortcuts"))
            );
            last
        } else if name == "slash" {
            let first = usize::from(rows) - 7;
            assert!(lines[first].starts_with("❯ /why"));
            assert!(lines[first - 1].starts_with('╰'));
            assert!(lines[first - 2].contains("│ > /"));
            assert!(lines[first - 3].starts_with('╭'));
            assert!(lines.iter().all(|line| !line.contains("? for shortcuts")));
            first
        } else {
            let status = lines
                .iter()
                .position(|s| s.contains("? for shortcuts"))
                .unwrap();
            assert!(
                status == usize::from(rows) - 1
                    && status >= 3
                    && lines[status - 1].starts_with('╰')
                    && lines[status - 2].contains("│ > ")
                    && lines[status - 3].starts_with('╭'),
                "{lines:?}"
            );
            status
        };
        assert!(!screen.alternate_screen());
        assert!(!screen.contents().contains(['✻', '✶', '✳']));
        for (row, line) in lines.iter().enumerate() {
            assert!(
                !screen.row_wrapped(row as u16),
                "{name} overflows row {row}: {line}"
            );
            if line.contains('⏺') {
                assert!(line.starts_with("⏺ "), "{name}: {line}");
            }
            if line.contains('◆') && !line.starts_with('│') && row != status {
                assert!(line.starts_with("◆ "), "{name}: {line}");
            }
            if line.contains('⎿') {
                assert!(line.starts_with("  ⎿  "), "{name}: {line}");
            }
        }
        let shown = screen
            .rows_formatted(0, cols)
            .map(|row| {
                String::from_utf8(row)
                    .unwrap()
                    .trim_end()
                    .replace('\x1b', "<ESC>")
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/golden/tui/{name}-{cols}x{rows}.txt"));
        if let Some(dir) = std::env::var_os("LANGSPAN_TUI_CAPTURE_DIR") {
            fs::write(Path::new(&dir).join(path.file_name().unwrap()), &shown).unwrap();
        }
        let mut expected = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}\n{shown}", path.display()));
        if theme == "0;15" {
            expected = expected
                .replace("2;244;243;239", "2;21;21;19")
                .replace("2;161;161;170", "2;63;62;68");
        }
        assert_eq!(expected, shown, "{name} on {theme}");
    }
}

fn desktop(home: &Path, repo: &Path, theme: &str) -> Command {
    let bin = home.join("bin");
    support::fake_services(&bin);
    let mut cmd = tui(home, repo);
    cmd.env("PATH", support::launch_path(&bin))
        .env_remove("NO_COLOR")
        .env("COLORFGBG", theme);
    cmd
}

fn workspace() -> (std::path::PathBuf, Story, clock::Fixture) {
    let base = support::scratch_dir("qg");
    let home = base.join("home");
    let repo = home.join("repo");
    fs_setup(&home, &repo);
    let story = Story {
        state: home.join(".local/state/langspan"),
        repo: repo.canonicalize().unwrap(),
    };
    let daemon = clock::Fixture::open(&story.state);
    let request = langspan_core::Request::new(
        "seed-workspace",
        langspan_core::Command::WorkspaceRegister {
            workspace_id: "w1".into(),
            root: story.repo.to_str().unwrap().into(),
        },
    );
    let registered = langspan::ipc::client::call(&story.state, &request).unwrap();
    assert!(
        matches!(registered.outcome, langspan_core::Outcome::Workspace { .. }),
        "{registered:?}"
    );
    (home, story, daemon)
}

fn matrix(rows: u16, cols: u16, theme: &str) {
    let (home, story, clock) = workspace();
    let mut grid = shell_grid(&home, &story.repo, rows, cols, theme);
    grid.see("? for shortcuts");
    grid.snapshot("workspace", theme);
    grid.session.send(b"/");
    grid.see("why an agent is waiting");
    grid.snapshot("slash", theme);
    grid.session.send(b"\x1b");
    grid.until("menu dismissed", |s| !s.contains("why an agent is waiting"));
    assert_eq!(story.claude("PostToolUse", "Read", "read"), "read_recorded");
    grid.see("Claude Code joined");
    grid.until("logo gone once the swarm is active", |s| !s.contains(['▀', '▄']));
    clock.advance();
    story.codex("SessionStart", "join");
    grid.see("● Codex working");
    assert_eq!(story.codex("PreToolUse", "edit"), "admitted");
    grid.until("working feed and row", |s| {
        s.contains("Codex working on src/theme.css") && s.contains("● Codex")
    });
    grid.snapshot("stream", theme);
    clock.advance();
    assert_eq!(story.claude("PreToolUse", "Write", "hold"), "denied");
    grid.until("waiting feed and row", |s| {
        s.contains("Claude Code is waiting:") && s.contains("◐ Claude Code")
    });
    grid.snapshot("held", theme);
    grid.session.send(b"/why Claude Code\r");
    grid.until("completed why reply", |s| {
        s.contains("It resumes when that edit finishes.") && s.contains("│ > Type / for commands")
    });
    grid.snapshot("why", theme);
    clock.advance();
    if cols == 120 {
        terminal::resize(&grid.session.master, 24, 80);
        grid.parser.screen_mut().set_size(24, 80);
    }
    assert_eq!(story.codex("PostToolUse", "edit"), "observed");
    assert_eq!(story.claude("PreToolUse", "Write", "retry"), "admitted");
    grid.until("settled edit", |s| {
        s.contains("Claude Code resumed") && !s.contains("◐ Claude Code")
    });
    let path = format!("src/{}.rs", "w".repeat(144));
    fs::write(story.repo.join(&path), "").unwrap();
    assert_eq!(
        story.claude_file("PostToolUse", "Read", "wrapped-read", &path),
        "read_recorded"
    );
    assert_eq!(
        story.claude_file("PreToolUse", "Write", "wrapped", &path),
        "admitted"
    );
    grid.until("wrapped event", |s| {
        s.lines()
            .any(|l| l.trim_start().starts_with("www") && l.trim_end().ends_with(".rs"))
    });
    let lines: Vec<_> = grid.parser.screen().rows(0, 80).collect();
    let at = lines
        .iter()
        .rposition(|s| s.trim_end() == "◆ Claude Code working on")
        .unwrap();
    let mut rendered = String::new();
    for row in &lines[at + 1..] {
        let piece = row
            .strip_prefix("  ")
            .expect("wrapped text begins at column three")
            .trim_end();
        rendered.push_str(piece);
        if rendered.ends_with(".rs") {
            break;
        }
    }
    assert_eq!(rendered, path);
    grid.session.send(b"\x03\x03");
    grid.see("exit=0");
    grid.session.send(b"ready\n");
    grid.see("shell received ready");
    support::wait_until("clean exit", Duration::from_secs(5), || {
        grid.session.exited()
    });
    assert!(grid.session.child.child().wait().unwrap().success());
    roster(rows, cols, theme);
}

fn roster(rows: u16, cols: u16, theme: &str) {
    let (home, story, clock) = workspace();
    let members = [
        ("lead", "claude-code", "claude-code.seed-lead"),
        ("worker", "codex", "codex.seed-worker"),
    ]
    .map(|(name, host, id)| langspan_core::SwarmReservation {
        name: name.into(),
        host: host.into(),
        session_id: id.into(),
        lead: name == "lead",
    });
    let start = langspan_core::Request::new(
        "seed-roster",
        langspan_core::Command::SwarmStart {
            swarm_id: "gate-swarm".into(),
            workspace_id: "w1".into(),
            members: members.into(),
        },
    );
    let response = langspan::ipc::client::call(&story.state, &start).unwrap();
    assert!(
        matches!(response.outcome, langspan_core::Outcome::Swarm { .. }),
        "{response:?}"
    );
    for id in ["claude-code.seed-lead", "codex.seed-worker"] {
        clock.advance();
        let join = langspan_core::Request::new(
            id,
            langspan_core::Command::SessionRegister {
                session_id: id.into(),
                workspace_id: "w1".into(),
                parent: None,
                headless: false,
            },
        );
        let joined = langspan::ipc::client::call(&story.state, &join).unwrap();
        assert!(
            !matches!(joined.outcome, langspan_core::Outcome::Error { .. }),
            "{joined:?}"
        );
    }
    let mut live = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut live, &home)
        .current_dir(&story.repo)
        .arg("live")
        .env("LANGSPAN_STATE_DIR", &story.state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("COLORFGBG", theme)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor");
    let mut swarm = Grid::open(&live, rows, cols);
    swarm.until("swarm roster", |s| {
        s.contains("lead") && s.contains("worker") && s.contains("? for shortcuts")
    });
    swarm.snapshot("swarm", theme);
}

#[test]
fn agent_age_follows_the_fixture_clock_not_host_uptime() {
    let (_home, story, clock) = workspace();
    assert_eq!(story.claude("PostToolUse", "Read", "read"), "read_recorded");
    clock.advance();
    let read = langspan_core::Request::new("age", langspan_core::Command::Dashboard);
    let response = langspan::ipc::client::call(&story.state, &read).unwrap();
    let langspan_core::Outcome::Dashboard { dashboard } = response.outcome else {
        panic!("{response:?}")
    };
    let claude = dashboard
        .agents
        .iter()
        .find(|a| a.session == "f1e66ebf")
        .expect("claude row");
    assert_eq!(claude.active_age_ms, Some(100), "{claude:?}");
}

#[test]
fn dark_80x24() {
    matrix(24, 80, "15;0");
}
#[test]
fn light_80x24() {
    matrix(24, 80, "0;15");
}
#[test]
fn dark_120x40() {
    matrix(40, 120, "15;0");
}
#[test]
fn light_120x40() {
    matrix(40, 120, "0;15");
}

fn shell_grid(home: &Path, repo: &Path, rows: u16, cols: u16, theme: &str) -> Grid {
    let cmd = desktop(home, repo, theme);
    let mut shell = Command::new("sh");
    for (key, value) in cmd.get_envs() {
        if let Some(value) = value {
            shell.env(key, value);
        }
    }
    shell.current_dir(repo)
        .args(["-c", "printf '\\033[999;1Hprior shell output\\n'; \"$@\"; rc=$?; echo exit=$rc; read -r reply; i=0; while [ $i -lt 40 ]; do echo; i=$((i+1)); done; echo \"shell received $reply\"; exit \"$rc\"", "sh"])
        .arg(cmd.get_program()).args(cmd.get_args());
    Grid::open(&shell, rows, cols)
}

fn first_run(rows: u16, cols: u16, theme: &str) -> (Grid, std::path::PathBuf) {
    let home = support::scratch_dir("first").join("first-run");
    fs::create_dir(&home).unwrap();
    fs::create_dir(home.join(".grok")).unwrap();
    let mut grid = shell_grid(&home, &home, rows, cols, theme);
    grid.see("Say what you want built, or / for commands");
    grid.see("? for shortcuts");
    grid.snapshot("first-run", theme);
    grid.session.send(b"build a calendar\r");
    grid.see("Start a swarm on \"build a calendar\"?");
    (grid, home)
}

#[test]
fn first_goal_offers_every_supported_host() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        for theme in ["15;0", "0;15"] {
            let home = support::scratch_dir("four").join("first-run");
            for host in [".claude", ".codex", ".grok", ".gemini/antigravity-cli"] {
                fs::create_dir_all(home.join(host)).unwrap();
            }
            let mut grid = shell_grid(&home, &home, rows, cols, theme);
            grid.see("Say what you want built, or / for commands");
            grid.session.send(b"build a calendar\r");
            grid.see("Start a swarm on \"build a calendar\"?");
            grid.see("Found Claude Code, Codex, Grok Build, and Antigravity on this machine.");
            grid.see("❯ 1. Yes, all four");
            grid.session.send(b"2\r");
            grid.see("4. [✓] Antigravity");
            grid.session.send(b"4");
            grid.see("❯ 4. [ ] Antigravity");
        }
    }
}

#[test]
fn approve_onboarding() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        for theme in ["15;0", "0;15"] {
            let (mut grid, home) = first_run(rows, cols, theme);
            grid.snapshot("onboarding", theme);
            grid.session.send(b"1\r");
            grid.see("Connected Grok Build");
            assert!(home.join(".grok/hooks/langspan.json").is_file());
            grid.session.send(b"\x1b");
            grid.see("│ > Say what you want built");
            grid.session.send(b"/");
            grid.see("why an agent is waiting");
            grid.session.send(b"\x03\x03");
            grid.see("exit=0");
            grid.session.send(b"ready\n");
            grid.see("shell received ready");
        }
    }
}

#[test]
fn chooser_keys_move_the_cursor_toggle_and_cancel() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        for theme in ["15;0", "0;15"] {
            let (mut grid, home) = first_run(rows, cols, theme);
            grid.session.send(b"\x1b[B");
            grid.see("❯ 2. Let me choose");
            grid.session.send(b"\x1b[A");
            grid.see("❯ 1. Yes, connect Grok Build");
            grid.session.send(b"2\r");
            grid.see("❯ 1. [✓] Grok Build");
            grid.snapshot("chooser", theme);
            grid.session.send(b"1");
            grid.see("❯ 1. [ ] Grok Build");
            grid.session.send(b"\x1b");
            grid.see("❯ 2. Let me choose");
            grid.session.send(b"\x1b");
            grid.see("│ > build a calendar");
            assert!(!home.join(".grok/hooks/langspan.json").exists());
        }
    }
}

#[test]
fn prior_shell_output_only_in_history() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        for theme in ["15;0", "0;15"] {
            let (mut grid, _) = first_run(rows, cols, theme);
            assert!(
                grid.parser.screen().contents().contains("LangSpan")
                    && grid
                        .parser
                        .screen()
                        .contents()
                        .contains("Say what you want built.")
            );
            assert!(
                !grid
                    .parser
                    .screen()
                    .rows(0, cols)
                    .any(|row| row.contains("prior shell output"))
            );
            grid.snapshot("onboarding", theme);
            grid.parser.screen_mut().set_scrollback(512);
            assert!(
                grid.parser
                    .screen()
                    .contents()
                    .contains("prior shell output")
            );
        }
    }
}

#[test]
fn onboarding_border_spans_the_gutter() {
    let (grid, _) = first_run(24, 80, "15;0");
    let lines: Vec<_> = grid.parser.screen().rows(0, 80).collect();
    let title = lines
        .iter()
        .position(|line| line.contains("Start a swarm on"))
        .unwrap();
    assert!(lines[title].starts_with('│') && lines[title].ends_with('│'));
    assert_eq!(
        grid.parser
            .screen()
            .cell(title as u16, 79)
            .unwrap()
            .contents(),
        "│"
    );
}

#[test]
fn prompt_follows_short_transcript() {
    let (mut grid, _) = first_run(40, 120, "15;0");
    grid.session.send(b"\x1b");
    grid.see("│ > build a calendar");
    grid.session.send(b"\x1b");
    grid.until("workspace", |s| {
        !s.contains("Start a swarm on") && s.contains("? for shortcuts")
    });
    let lines: Vec<_> = grid.parser.screen().rows(0, 120).collect();
    let prompt = lines
        .windows(2)
        .position(|pair| pair[0].starts_with('╭') && pair[1].contains("│ > "))
        .unwrap();
    assert!(prompt > 0 && !lines[prompt - 1].trim().is_empty());
    assert_eq!(prompt + 4, lines.len());
    assert!(
        lines[langspan::tui::logo::LOGO_ROWS..prompt - 1]
            .iter()
            .all(|s| s.trim().is_empty())
    );
}

#[test]
fn visible_cells_use_the_brand_palette() {
    let palette = include_str!("../../docs/assets/brand/COLORS.txt");
    for entry in
        fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tui")).unwrap()
    {
        let path = entry.unwrap().path();
        let source = fs::read_to_string(&path).unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap();
        let (rows, cols) = match name.rsplit('-').next() {
            Some("80x24") => (24, 80),
            Some("120x40") => (40, 120),
            _ => panic!("unknown grid size in {name}"),
        };
        let mut parser = vt100::Parser::new(rows, cols, 0);
        for (row, text) in source.lines().enumerate() {
            parser.process(
                format!(
                    "\x1b[{};1H\x1b[0m{}",
                    row + 1,
                    text.replace("<ESC>", "\x1b")
                )
                .as_bytes(),
            );
        }
        for y in 0..rows {
            for x in 0..cols {
                let cell = parser.screen().cell(y, x).unwrap();
                for color in [cell.fgcolor(), cell.bgcolor()] {
                    match color {
                        vt100::Color::Default => (),
                        vt100::Color::Rgb(r, g, b) => {
                            assert!(palette.contains(&format!("#{r:02X}{g:02X}{b:02X}")))
                        }
                        c => panic!("unlisted color {c:?} at {x},{y} in {}", path.display()),
                    }
                }
            }
        }
    }
}

#[test]
fn second_interrupt_restores_the_shell_and_preserves_history() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        let (mut grid, _) = first_run(rows, cols, "15;0");
        grid.session.send(b"\x1b");
        grid.see("│ > build a calendar");
        grid.session.send(b"\x1b");
        grid.see("│ > Say what you want built");
        grid.session.send(b"/why Nobody\r");
        grid.see("> /why Nobody");
        grid.session.send(b"\x03");
        grid.see("Press Ctrl-C again to exit");
        grid.snapshot("exit", "15;0");
        grid.session.send(b"\x03");
        grid.see("exit=0");
        grid.session.send(b"ready\n");
        grid.see("shell received ready");
        assert!(!grid.parser.screen().contents().contains("> /why Nobody"));
        let mut history = grid.parser.screen().clone();
        let mut transcript = String::new();
        for offset in 1..=512 {
            history.set_scrollback(offset);
            if history.scrollback() < offset {
                break;
            }
            transcript.push_str(&history.contents());
        }
        assert!(transcript.contains("> /why Nobody"));
    }
}

fn capture_roster(count: usize, rows: u16, cols: u16, theme: &str) {
    let (home, story, clock) = workspace();
    for index in 0..count {
        let host = ["claude-code", "codex", "grok", "antigravity"][index % 4];
        clock.advance();
        let request = langspan_core::Request::new(
            format!("register-worker-{index}"),
            langspan_core::Command::SessionRegister {
                workspace_id: "w1".into(),
                session_id: format!("{host}.worker-{index}"),
                parent: None,
                headless: false,
            },
        );
        let reply = langspan::ipc::client::call(&story.state, &request).unwrap();
        assert!(
            matches!(reply.outcome, langspan_core::Outcome::Session { .. }),
            "{reply:?}"
        );
    }
    let footer = format!("{count} agents · 0 conflicts prevented");
    let mut grid = Grid::open(&desktop(&home, &story.repo, theme), rows, cols);
    grid.until("complete scaled roster", |s| {
        s.lines().last().is_some_and(|line| {
            line.contains(&footer) && line.trim_end().ends_with("? for shortcuts")
        })
    });
    grid.snapshot(&format!("swarm-{count}"), theme);
}

fn scaled_roster(count: usize, rows: u16, cols: u16) {
    for theme in ["15;0", "0;15"] {
        capture_roster(count, rows, cols, theme);
    }
}

#[test]
fn scaled_roster_4_80x24() {
    scaled_roster(4, 24, 80);
}

#[test]
fn scaled_roster_4_120x40() {
    scaled_roster(4, 40, 120);
}

#[test]
fn scaled_roster_20_80x24() {
    scaled_roster(20, 24, 80);
}

#[test]
fn scaled_roster_20_120x40() {
    scaled_roster(20, 40, 120);
}
