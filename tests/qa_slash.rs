#![cfg(unix)]

mod support;
#[path = "support/tui_grid.rs"]
mod tui_grid;

use std::process::Command;
use tui_grid::Grid;
use vt100::Color;

#[test]
#[ignore = "PTY session leader"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected role {role}"));
}

fn launch(rows: u16, cols: u16, theme: &str) -> Grid {
    let home = support::scratch_dir("qa-slash");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cmd, &home)
        .current_dir(&home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("COLORFGBG", theme)
        .env_remove("NO_COLOR")
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .arg("--home")
        .arg(&home);
    let mut grid = Grid::open(&cmd, rows, cols);
    grid.see("? for shortcuts");
    grid
}

#[test]
fn unlisted_commands_and_exit_confirmation_under_the_slash_menu() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        let mut grid = launch(rows, cols, "15;0");
        for typed in ["/he", "/ex", "/lo"] {
            grid.session.send(typed.as_bytes());
            grid.see(&format!("│ > {typed}"));
            grid.see("? for shortcuts");
            let shown = grid.parser.screen().contents();
            assert!(!shown.contains("No command starts with"), "{shown}");
            grid.session.send(b"\x1b");
            grid.see("│ > Say what you want built");
        }
        grid.session.send(b"/");
        grid.see("why an agent is waiting");
        grid.session.send(b"\x03");
        grid.see("Press Ctrl-C again to exit");
        grid.see("│ > /");
        grid.session.send(b"\x03");
        assert!(!grid.session.pump(std::time::Duration::from_secs(10)));
    }
}

#[test]
fn slash_selection_filter_completion_and_escape() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        for theme in ["15;0", "0;15"] {
            let mut grid = launch(rows, cols, theme);
            grid.session.send(b"/");
            grid.see("why an agent is waiting");
            let screen = grid.parser.screen();
            assert!(
                !screen.contents().contains("? for shortcuts"),
                "{}",
                screen.contents()
            );
            let lines: Vec<_> = screen.rows(0, cols).collect();
            let top = usize::from(rows - 7);
            assert!(lines[top - 1].starts_with('╰'));
            assert!(lines[top].starts_with("❯ /why      why an agent"));
            for y in rows - 7..rows {
                let name = screen.cell(y, 2).unwrap();
                let selected = y == rows - 7;
                let accent = Color::Rgb(216, 120, 89);
                assert_eq!(name.bold(), selected);
                assert_eq!(
                    name.fgcolor(),
                    if selected { accent } else { Color::Default }
                );
                assert_eq!(screen.cell(y, 0).unwrap().fgcolor(), name.fgcolor());
                let description = screen.cell(y, 12).unwrap();
                assert!(description.dim());
                assert!(!description.bold());
                assert_eq!(description.fgcolor(), Color::Default);
            }
            grid.session.send(b"s");
            grid.see("❯ /swarm");
            assert!(!grid.parser.screen().contents().contains("/doctor"));
            grid.session.send(b"\x1b[B");
            grid.see("❯ /status");
            grid.session.send(b"\t");
            grid.see("│ > /status ");
            grid.see("? for shortcuts");
            grid.session.send(b"\x1b");
            grid.see("│ > Say what you want built");
            grid.session.send(b"/xyz");
            grid.see("No command starts with /xyz. Esc to close");
            assert!(grid.parser.screen().cell(rows - 1, 4).unwrap().dim());
            grid.session.send(b"\x1b");
            grid.see("? for shortcuts");
            assert!(!grid.parser.screen().contents().contains("/xyz"));
            grid.session.send(b"/sw\r");
            grid.see("│ > /swarm ");
            grid.see("? for shortcuts");
        }
    }
}
