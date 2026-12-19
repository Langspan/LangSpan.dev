#![cfg(unix)]

mod support;
#[path = "support/tui_grid.rs"]
mod tui_grid;

use std::process::Command;
use tui_grid::Grid;
use vt100::Color;

const CORAL: Color = Color::Rgb(216, 120, 89);

#[test]
#[ignore = "PTY session leader"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected role {role}"));
}

fn launch(rows: u16, cols: u16, theme: &str) -> Grid {
    let home = support::scratch_dir("qa-color");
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

fn glyph(screen: &vt100::Screen, y: u16, symbol: &str) -> vt100::Cell {
    let (_, cols) = screen.size();
    (0..cols)
        .find_map(|x| {
            let cell = screen.cell(y, x).unwrap();
            (cell.contents() == symbol).then(|| cell.clone())
        })
        .unwrap_or_else(|| panic!("no {symbol} on row {y}\n{}", screen.contents()))
}

fn row_of(screen: &vt100::Screen, needle: &str) -> u16 {
    let (_, cols) = screen.size();
    screen
        .rows(0, cols)
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle}\n{}", screen.contents())) as u16
}

fn dim_default(cell: &vt100::Cell, label: &str) {
    assert!(cell.dim(), "{label}");
    assert_eq!(cell.fgcolor(), Color::Default, "{label}");
    assert_eq!(cell.bgcolor(), Color::Default, "{label}");
}

fn backgrounds_stay_in_the_logo(screen: &vt100::Screen) {
    let (rows, cols) = screen.size();
    for y in 0..rows {
        for x in 0..cols {
            let cell = screen.cell(y, x).unwrap();
            if cell.bgcolor() != Color::Default {
                assert!(y < 12, "fill at {x},{y} in {}", screen.contents());
            }
        }
    }
}

fn coral_outside_the_logo(screen: &vt100::Screen) -> String {
    let (rows, cols) = screen.size();
    let mut ink = String::new();
    for y in 0..rows {
        for x in 0..cols {
            let cell = screen.cell(y, x).unwrap();
            if cell.fgcolor() != CORAL {
                continue;
            }
            let piece = cell.contents();
            if piece.is_empty() || piece == " " {
                continue;
            }
            if y < 12 && matches!(piece, "▀" | "▄" | "█") {
                continue;
            }
            ink.push_str(piece);
        }
    }
    ink
}

#[test]
fn accent_is_the_cursor_the_mark_and_the_selected_name() {
    for (rows, cols) in [(24_u16, 80_u16), (40, 120)] {
        for theme in ["15;0", "0;15"] {
            let mut grid = launch(rows, cols, theme);
            let screen = grid.parser.screen().clone();
            let prompt = row_of(&screen, "Say what you want built, or / for commands");
            let cursor = glyph(&screen, prompt, ">");
            assert_eq!(cursor.fgcolor(), CORAL, "{cols}x{rows} {theme}");
            assert!(cursor.bold(), "{cols}x{rows} {theme}");
            dim_default(&glyph(&screen, prompt, "S"), "placeholder");
            let shortcuts = row_of(&screen, "? for shortcuts");
            dim_default(&glyph(&screen, shortcuts, "?"), "shortcuts");
            backgrounds_stay_in_the_logo(&screen);
            assert_eq!(
                coral_outside_the_logo(&screen),
                ">",
                "{cols}x{rows} {theme}\n{}",
                screen.contents()
            );

            grid.session.send(b"/");
            grid.see("why an agent is waiting");
            let screen = grid.parser.screen().clone();
            let top = rows - 7;
            let selected = screen.cell(top, 2).unwrap().clone();
            assert_eq!(selected.fgcolor(), CORAL);
            assert!(selected.bold());
            assert_eq!(screen.cell(top, 0).unwrap().contents(), "❯");
            assert_eq!(screen.cell(top, 0).unwrap().fgcolor(), CORAL);
            let description = screen.cell(top, 12).unwrap().clone();
            dim_default(&description, "slash description");
            for y in top + 1..rows {
                let name = screen.cell(y, 2).unwrap();
                assert_eq!(name.fgcolor(), Color::Default, "row {y}");
                assert!(!name.bold(), "row {y}");
                dim_default(screen.cell(y, 12).unwrap(), "unselected description");
            }
            let prompt = row_of(&screen, "│ > /");
            assert_eq!(glyph(&screen, prompt, ">").fgcolor(), CORAL);
            let listed = coral_outside_the_logo(&screen);
            assert!(listed.contains('❯'), "{listed}");
            assert!(listed.contains('>'), "{listed}");
            assert!(!listed.contains("swarm"), "{listed}");

            grid.session.send(b"\x1b");
            grid.see("│ > Say what you want built");
            grid.session.send(b"?");
            grid.see("Enter run");
            let screen = grid.parser.screen().clone();
            let why = row_of(&screen, "/why");
            assert_eq!(glyph(&screen, why, "/").fgcolor(), Color::Default);
            dim_default(screen.cell(why, 11).unwrap(), "help description");
            let prompt = row_of(&screen, "Say what you want built, or / for commands");
            assert_eq!(glyph(&screen, prompt, ">").fgcolor(), CORAL);
            assert_eq!(
                coral_outside_the_logo(&screen),
                ">",
                "{cols}x{rows} {theme} help\n{}",
                screen.contents()
            );
        }
    }
}
