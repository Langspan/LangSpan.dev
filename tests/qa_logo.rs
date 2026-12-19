#![cfg(unix)]

mod support;

#[path = "support/tui_grid.rs"]
mod tui_grid;

use std::{fs, path::Path, process::Command};

use tui_grid::Grid;

const WARM_WHITE: vt100::Color = vt100::Color::Rgb(244, 243, 239);
const NEAR_BLACK: vt100::Color = vt100::Color::Rgb(21, 21, 19);
const DARK_SLATE: vt100::Color = vt100::Color::Rgb(63, 62, 68);
const CORAL: vt100::Color = vt100::Color::Rgb(216, 120, 89);
const SLATE: vt100::Color = vt100::Color::Rgb(161, 161, 170);

fn launch_args(
    cols: u16,
    rows: u16,
    theme: &str,
    no_color: Option<&str>,
    term: &str,
    colorterm: Option<&str>,
    live: bool,
) -> Grid {
    let base = support::scratch_dir("qa-logo");
    let repo = base.join("sample-repo");
    fs::create_dir(&repo).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cmd, &base)
        .current_dir(&repo)
        .env("COLORFGBG", theme)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("TERM", term);
    if live {
        cmd.env("LANGSPAN_STATE_DIR", base.join(".local/state/langspan"))
            .arg("live");
    } else {
        cmd.arg("--home").arg(&base);
    }
    match no_color {
        Some(value) => {
            cmd.env("NO_COLOR", value);
        }
        None => {
            cmd.env_remove("NO_COLOR");
        }
    }
    match colorterm {
        Some(value) => {
            cmd.env("COLORTERM", value);
        }
        None => {
            cmd.env_remove("COLORTERM");
        }
    }
    let mut grid = Grid::open(&cmd, rows, cols);
    grid.see("? for shortcuts");
    grid
}

fn launch(
    cols: u16,
    rows: u16,
    theme: &str,
    no_color: Option<&str>,
    term: &str,
    colorterm: Option<&str>,
) -> Grid {
    launch_args(cols, rows, theme, no_color, term, colorterm, false)
}

fn has_half_blocks(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '▀' | '▄' | '█'))
}

fn find_phrase(screen: &vt100::Screen, cols: u16, rows: u16, phrase: &str) -> Option<(u16, u16)> {
    for y in 0..rows {
        let row: String = (0..cols)
            .map(|x| {
                let s = screen.cell(y, x).unwrap().contents();
                if s.is_empty() { " " } else { s }
            })
            .collect();
        if let Some(byte_idx) = row.find(phrase) {
            let col = row[..byte_idx].chars().count() as u16;
            return Some((y, col));
        }
    }
    None
}

#[test]
fn first_screen_shows_full_color_half_block_logo_and_welcome() {
    let palette_doc = include_str!("../docs/assets/brand/COLORS.txt");
    for (cols, rows) in [(80, 24), (120, 40)] {
        for (theme, primary, slate) in [
            ("15;0", WARM_WHITE, SLATE),
            ("0;7", NEAR_BLACK, DARK_SLATE),
            ("0;15", NEAR_BLACK, DARK_SLATE),
        ] {
            let mut grid = launch(cols, rows, theme, None, "xterm-256color", Some("truecolor"));
            let screen = grid.parser.screen();
            let contents = screen.contents();

            let mut min_y = rows;
            let mut max_y = 0u16;
            let mut min_x = cols;
            let mut max_x = 0u16;
            let mut saw_primary = false;
            let mut saw_coral = false;
            let mut saw_slate = false;
            let mut block_cells = 0usize;

            for y in 0..rows {
                assert!(
                    !screen.row_wrapped(y),
                    "{cols}x{rows} theme {theme} wrapped row {y}\n{contents}"
                );
                for x in 0..cols {
                    let cell = screen.cell(y, x).unwrap();
                    for color in [cell.fgcolor(), cell.bgcolor()] {
                        match color {
                            vt100::Color::Default => {}
                            vt100::Color::Rgb(r, g, b) => {
                                let hex = format!("#{r:02X}{g:02X}{b:02X}");
                                assert!(
                                    palette_doc.contains(&hex),
                                    "off-palette color {hex} at ({x},{y}) in {cols}x{rows} theme {theme}"
                                );
                            }
                            other => panic!("unexpected color {other:?} at ({x},{y})"),
                        }
                    }
                    if matches!(cell.contents(), "▀" | "▄" | "█") {
                        block_cells += 1;
                        min_y = min_y.min(y);
                        max_y = max_y.max(y);
                        min_x = min_x.min(x);
                        max_x = max_x.max(x);
                        for color in [cell.fgcolor(), cell.bgcolor()] {
                            if color == primary {
                                saw_primary = true;
                            }
                            if color == CORAL {
                                saw_coral = true;
                            }
                            if color == slate {
                                saw_slate = true;
                            }
                        }
                    }
                }
            }

            assert!(
                block_cells >= 40,
                "expected half-block logo cells in {cols}x{rows} theme {theme}, got {block_cells}\n{contents}"
            );
            let logo_width = max_x - min_x + 1;
            assert!(
                (18..=26).contains(&logo_width),
                "expected logo width about 24 cols, got {logo_width} ({min_x}..={max_x})\n{contents}"
            );
            assert!(
                saw_primary,
                "missing {primary:?} in logo on {theme}\n{contents}"
            );
            assert!(saw_coral, "missing #D87859 in logo\n{contents}");
            assert!(
                saw_slate,
                "missing {slate:?} in logo on {theme}\n{contents}"
            );

            let (title_y, title_x) = find_phrase(screen, cols, rows, "LangSpan")
                .unwrap_or_else(|| panic!("missing LangSpan title\n{contents}"));
            let (line1_y, line1_x) = find_phrase(screen, cols, rows, "Say what you want built.")
                .unwrap_or_else(|| panic!("missing tagline 1\n{contents}"));
            let (line2_y, line2_x) = find_phrase(screen, cols, rows, "Your agents split the work.")
                .unwrap_or_else(|| panic!("missing tagline 2\n{contents}"));
            let (hint_y, hint_x) = find_phrase(screen, cols, rows, "/ for commands")
                .unwrap_or_else(|| panic!("missing / for commands\n{contents}"));

            assert!(
                title_x > max_x && line1_x == title_x && line2_x == title_x && hint_x == title_x,
                "welcome text must align to the right of the logo (max_x={max_x}): title={title_x} l1={line1_x} l2={line2_x} hint={hint_x}\n{contents}"
            );
            assert!(
                title_y < line1_y && line1_y < line2_y && line2_y < hint_y,
                "welcome text rows out of order: {title_y}, {line1_y}, {line2_y}, {hint_y}\n{contents}"
            );
            assert!(
                title_y >= min_y && hint_y <= max_y,
                "welcome text must sit vertically centred beside logo ({min_y}..={max_y}): {title_y}..={hint_y}\n{contents}"
            );
            let top_pad = title_y - min_y;
            let bottom_pad = max_y - hint_y;
            assert!(
                top_pad.abs_diff(bottom_pad) <= 1,
                "welcome text not vertically centred: top_pad={top_pad} bottom_pad={bottom_pad}\n{contents}"
            );

            for dx in 0.."LangSpan".len() as u16 {
                assert!(
                    screen.cell(title_y, title_x + dx).unwrap().bold(),
                    "LangSpan must be bold"
                );
            }
            for (y, x, text) in [
                (line1_y, line1_x, "Say what you want built."),
                (line2_y, line2_x, "Your agents split the work."),
                (hint_y, hint_x, "/ for commands"),
            ] {
                for dx in 0..text.len() as u16 {
                    assert!(
                        screen.cell(y, x + dx).unwrap().dim(),
                        "{text:?} must be dim at ({}, {y})",
                        x + dx
                    );
                }
            }

            grid.session.send(b"\x03\x03");
        }
    }
}

#[test]
fn light_background_primary_ribbon_follows_terminal_color_depth() {
    for (term, index) in [("xterm", 0), ("xterm-256color", 233)] {
        let mut grid = launch(80, 24, "0;7", None, term, None);
        let ribbon = grid.parser.screen().cell(0, 13).unwrap();
        assert_eq!(ribbon.contents(), "█");
        assert_eq!(ribbon.fgcolor(), vt100::Color::Idx(index));
        grid.session.send(b"\x03\x03");
    }
}

fn xterm_256_rgb(index: u8) -> (i32, i32, i32) {
    const LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        16..=231 => {
            let i = usize::from(index - 16);
            (LEVELS[i / 36], LEVELS[i / 6 % 6], LEVELS[i % 6])
        }
        232..=255 => {
            let gray = 8 + 10 * i32::from(index - 232);
            (gray, gray, gray)
        }
        _ => panic!("system color {index} has no fixed RGB"),
    }
}

#[test]
fn light_background_slate_ribbon_uses_nearest_xterm_256_color() {
    let vt100::Color::Rgb(r, g, b) = DARK_SLATE else {
        unreachable!()
    };
    let target = (i32::from(r), i32::from(g), i32::from(b));
    let nearest = (16..=255u8)
        .min_by_key(|&index| {
            let (cr, cg, cb) = xterm_256_rgb(index);
            (cr - target.0).pow(2) + (cg - target.1).pow(2) + (cb - target.2).pow(2)
        })
        .unwrap();
    let mut grid = launch(80, 24, "0;7", None, "xterm-256color", None);
    let screen = grid.parser.screen();
    let mut inks = std::collections::BTreeSet::new();
    for y in 0..24 {
        for x in 0..80 {
            let cell = screen.cell(y, x).unwrap();
            if matches!(cell.contents(), "▀" | "▄" | "█") {
                for color in [cell.fgcolor(), cell.bgcolor()] {
                    if let vt100::Color::Idx(index) = color {
                        inks.insert(index);
                    }
                }
            }
        }
    }
    assert_eq!(
        inks,
        std::collections::BTreeSet::from([173, 233, nearest]),
        "{}",
        screen.contents()
    );
    grid.session.send(b"\x03\x03");
}

#[test]
fn narrow_terminal_below_60_columns_shows_one_line_welcome() {
    for cols in [59u16, 50] {
        let mut grid = launch(cols, 24, "15;0", None, "xterm-256color", Some("truecolor"));
        let screen = grid.parser.screen();
        let contents = screen.contents();
        let first_row: String = screen.rows(0, cols).next().unwrap();
        assert_eq!(
            first_row.trim_end(),
            "◆ LangSpan  say what you want built",
            "{cols}x24\n{contents}"
        );
        assert!(
            !has_half_blocks(&contents),
            "narrow terminal must not draw half-block logo\n{contents}"
        );
        assert_eq!(screen.cell(0, 0).unwrap().fgcolor(), CORAL);
        assert!(screen.cell(0, 2).unwrap().bold());
        assert!(screen.cell(0, 12).unwrap().dim());
        grid.session.send(b"\x03\x03");
    }

    let mut at_60 = launch(60, 24, "15;0", None, "xterm-256color", Some("truecolor"));
    let screen = at_60.parser.screen();
    let contents = screen.contents();
    assert!(
        has_half_blocks(&contents),
        "60 columns must show the half-block logo\n{contents}"
    );
    assert!(
        contents.contains("Your agents split the work."),
        "60 columns must keep the welcome copy\n{contents}"
    );
    for y in 0..24 {
        assert!(!screen.row_wrapped(y), "60x24 wrapped row {y}\n{contents}");
    }
    at_60.session.send(b"\x03\x03");
}

#[test]
fn no_color_and_dumb_term_show_one_line_welcome_without_color() {
    for (no_color, term, colorterm, live) in [
        (Some("1"), "xterm-256color", Some("truecolor"), false),
        (None, "dumb", Some("truecolor"), true),
    ] {
        for (cols, rows) in [(80, 24), (120, 40)] {
            let mut grid = launch_args(cols, rows, "15;0", no_color, term, colorterm, live);
            let screen = grid.parser.screen();
            let contents = screen.contents();
            let first_row: String = screen.rows(0, cols).next().unwrap();
            assert_eq!(
                first_row.trim_end(),
                "◆ LangSpan  say what you want built",
                "no_color={no_color:?} term={term} {cols}x{rows}\n{contents}"
            );
            assert!(
                !has_half_blocks(&contents),
                "no_color={no_color:?} term={term} must not draw half-block logo\n{contents}"
            );
            for y in 0..rows {
                for x in 0..cols {
                    let cell = screen.cell(y, x).unwrap();
                    assert_eq!(cell.fgcolor(), vt100::Color::Default);
                    assert_eq!(cell.bgcolor(), vt100::Color::Default);
                }
            }
            grid.session.send(b"\x03\x03");
        }
    }
}

#[test]
fn logo_scrolls_away_once_activity_fills_the_screen() {
    let mut grid = launch(80, 24, "15;0", None, "xterm-256color", Some("truecolor"));
    assert!(has_half_blocks(&grid.parser.screen().contents()));
    for i in 0..10 {
        let cmd = format!("/event-{i}");
        grid.session.send(format!("{cmd}\r").as_bytes());
        grid.see(&format!("Unknown command {cmd}"));
    }
    let visible = grid.parser.screen().contents();
    assert!(
        !has_half_blocks(&visible),
        "logo must scroll away once events fill the screen\n{visible}"
    );
    let mut history = grid.parser.screen().clone();
    let in_scrollback = (1..=512).any(|offset| {
        history.set_scrollback(offset);
        has_half_blocks(&history.contents())
    });
    assert!(in_scrollback, "logo should remain in terminal scrollback");
    grid.session.send(b"\x03\x03");
}

fn seed_workspace(state: &Path, repo: &Path) {
    let request = langspan_core::Request::new(
        "seed-ws",
        langspan_core::Command::WorkspaceRegister {
            workspace_id: "w1".into(),
            root: repo.canonicalize().unwrap().to_str().unwrap().into(),
        },
    );
    let reply = langspan::ipc::client::call(state, &request).unwrap();
    assert!(
        matches!(reply.outcome, langspan_core::Outcome::Workspace { .. }),
        "{reply:?}"
    );
}

fn start_daemon_swarm(state: &Path) {
    let members = [
        ("lead", "claude-code", "claude-code.logo-lead"),
        ("worker", "codex", "codex.logo-worker"),
    ]
    .map(|(name, host, id)| langspan_core::SwarmReservation {
        name: name.into(),
        host: host.into(),
        session_id: id.into(),
        lead: name == "lead",
    });
    let start = langspan_core::Request::new(
        "logo-swarm",
        langspan_core::Command::SwarmStart {
            swarm_id: "logo-swarm".into(),
            workspace_id: "w1".into(),
            members: members.into(),
        },
    );
    let reply = langspan::ipc::client::call(state, &start).unwrap();
    assert!(
        matches!(reply.outcome, langspan_core::Outcome::Swarm { .. }),
        "{reply:?}"
    );
    for id in ["claude-code.logo-lead", "codex.logo-worker"] {
        let join = langspan_core::Request::new(
            id,
            langspan_core::Command::SessionRegister {
                session_id: id.into(),
                workspace_id: "w1".into(),
                parent: None,
                headless: false,
            },
        );
        let joined = langspan::ipc::client::call(state, &join).unwrap();
        assert!(
            !matches!(joined.outcome, langspan_core::Outcome::Error { .. }),
            "{joined:?}"
        );
    }
}

fn launch_live_in(base: &Path, repo: &Path, state: &Path, cols: u16, rows: u16) -> Grid {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cmd, base)
        .current_dir(repo)
        .arg("live")
        .env("LANGSPAN_STATE_DIR", state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("COLORFGBG", "15;0")
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env_remove("NO_COLOR");
    Grid::open(&cmd, rows, cols)
}

#[test]
fn existing_swarm_hides_logo_and_welcome_on_first_frame() {
    for (cols, rows) in [(80, 24), (120, 40)] {
        let base = support::scratch_dir("qa-logo-existing");
        let repo = base.join("repo");
        fs::create_dir(&repo).unwrap();
        let state = support::socket_fits(base.join("s"));
        support::private_dir(&state);
        let _daemon = support::coordinator(&state);
        seed_workspace(&state, &repo);
        start_daemon_swarm(&state);

        let mut grid = launch_live_in(&base, &repo, &state, cols, rows);
        grid.until("existing swarm frame", |s| {
            s.contains("lead") && s.contains("worker") && s.contains("? for shortcuts")
        });
        let visible = grid.parser.screen().contents();
        assert!(
            !has_half_blocks(&visible),
            "existing swarm must not show half-block logo on first frame ({cols}x{rows})\n{visible}"
        );
        assert!(
            !visible.contains("Say what you want built.")
                && !visible.contains("Your agents split the work.")
                && !visible.contains("◆ LangSpan"),
            "existing swarm must not show welcome copy on first frame ({cols}x{rows})\n{visible}"
        );
        assert!(visible.contains("2 agents"), "{visible}");
        grid.session.send(b"\x03\x03");
    }
}

#[test]
fn starting_first_swarm_scrolls_welcome_away_on_first_active_frame() {
    let base = support::scratch_dir("qa-logo-start");
    let repo = base.join("repo");
    fs::create_dir(&repo).unwrap();
    let state = support::socket_fits(base.join("s"));
    support::private_dir(&state);
    let _daemon = support::coordinator(&state);
    seed_workspace(&state, &repo);

    let mut grid = launch_live_in(&base, &repo, &state, 80, 24);
    grid.until("idle welcome", |s| {
        s.contains("? for shortcuts") && has_half_blocks(s)
    });
    assert!(
        grid.parser
            .screen()
            .contents()
            .contains("Say what you want built.")
    );

    for i in 0..4 {
        let cmd = format!("/event-{i}");
        grid.session.send(format!("{cmd}\r").as_bytes());
        grid.see(&format!("Unknown command {cmd}"));
    }
    assert!(has_half_blocks(&grid.parser.screen().contents()));
    start_daemon_swarm(&state);
    grid.until("first active swarm frame", |s| {
        s.contains("lead") && s.contains("worker")
    });
    let visible = grid.parser.screen().contents();
    assert!(
        !has_half_blocks(&visible),
        "logo must depart on first active swarm frame before further commands\n{visible}"
    );
    assert!(
        !visible.contains("Say what you want built.")
            && !visible.contains("Your agents split the work.")
            && !visible.contains("◆ LangSpan"),
        "welcome copy must depart on first active swarm frame\n{visible}"
    );
    let mut history = grid.parser.screen().clone();
    let in_scrollback = (1..=512).any(|offset| {
        history.set_scrollback(offset);
        has_half_blocks(&history.contents())
    });
    assert!(
        in_scrollback,
        "logo should scroll into terminal scrollback when the swarm starts"
    );
    grid.session.send(b"\x03\x03");
}

#[test]
fn resizing_idle_first_screen_wide_to_narrow_to_wide_reselects_welcome() {
    let mut wide = launch(80, 24, "15;0", None, "xterm-256color", Some("truecolor"));
    assert!(has_half_blocks(&wide.parser.screen().contents()));

    support::terminal::resize(&wide.session.master, 24, 59);
    wide.parser.screen_mut().set_size(24, 59);
    wide.until("narrow welcome after shrink", |s| {
        s.contains("◆ LangSpan  say what you want built") && !has_half_blocks(s)
    });
    let narrow_row: String = wide.parser.screen().rows(0, 59).next().unwrap();
    assert_eq!(narrow_row.trim_end(), "◆ LangSpan  say what you want built");
    assert!(!has_half_blocks(&wide.parser.screen().contents()));

    support::terminal::resize(&wide.session.master, 24, 80);
    wide.parser.screen_mut().set_size(24, 80);
    wide.until("wide logo after grow", |s| {
        has_half_blocks(s) && s.contains("Your agents split the work.")
    });
    for y in 0..24 {
        assert!(!wide.parser.screen().row_wrapped(y), "row {y} wrapped");
    }
    wide.session.send(b"\x03\x03");
}

#[test]
fn resizing_idle_first_screen_narrow_to_wide_to_narrow_reselects_welcome() {
    let mut narrow = launch(59, 24, "15;0", None, "xterm-256color", Some("truecolor"));
    assert!(!has_half_blocks(&narrow.parser.screen().contents()));
    assert_eq!(
        narrow
            .parser
            .screen()
            .rows(0, 59)
            .next()
            .unwrap()
            .trim_end(),
        "◆ LangSpan  say what you want built"
    );

    support::terminal::resize(&narrow.session.master, 24, 80);
    narrow.parser.screen_mut().set_size(24, 80);
    narrow.until("wide logo from narrow start", |s| {
        has_half_blocks(s) && s.contains("Your agents split the work.")
    });

    support::terminal::resize(&narrow.session.master, 24, 59);
    narrow.parser.screen_mut().set_size(24, 59);
    narrow.until("narrow welcome restored", |s| {
        s.contains("◆ LangSpan  say what you want built") && !has_half_blocks(s)
    });
    narrow.session.send(b"\x03\x03");
}

#[test]
#[ignore = "leads a terminal session for the tests here"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("no {role} stand-in here"));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SvgInk {
    WarmWhite,
    Coral,
    Slate,
}

impl SvgInk {
    fn from_hex(hex: &str) -> Option<Self> {
        match hex.trim() {
            "#F4F3EF" | "#f4f3ef" => Some(Self::WarmWhite),
            "#D87859" | "#d87859" => Some(Self::Coral),
            "#A1A1AA" | "#a1a1aa" => Some(Self::Slate),
            _ => None,
        }
    }

    fn to_char(self) -> char {
        match self {
            Self::WarmWhite => 'W',
            Self::Coral => 'C',
            Self::Slate => 'S',
        }
    }
}

struct SvgLayer {
    ink: SvgInk,
    subpaths: Vec<Vec<(f64, f64)>>,
}

fn parse_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')?;
    Some(&tag[start..start + end])
}

fn parse_path(d: &str) -> Vec<Vec<(f64, f64)>> {
    const BEZIER_STEPS: usize = 16;
    let tokens: Vec<&str> = d.split_whitespace().collect();
    let mut subpaths = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::new();
    let mut pos = (0.0, 0.0);
    let mut i = 0;
    while i < tokens.len() {
        match tokens[i] {
            "M" if i + 2 < tokens.len() => {
                if !current.is_empty() {
                    subpaths.push(std::mem::take(&mut current));
                }
                let x: f64 = tokens[i + 1].parse().unwrap_or(0.0);
                let y: f64 = tokens[i + 2].parse().unwrap_or(0.0);
                pos = (x, y);
                current.push(pos);
                i += 3;
            }
            "L" if i + 2 < tokens.len() => {
                let x: f64 = tokens[i + 1].parse().unwrap_or(0.0);
                let y: f64 = tokens[i + 2].parse().unwrap_or(0.0);
                pos = (x, y);
                current.push(pos);
                i += 3;
            }
            "Q" if i + 4 < tokens.len() => {
                let cx: f64 = tokens[i + 1].parse().unwrap_or(0.0);
                let cy: f64 = tokens[i + 2].parse().unwrap_or(0.0);
                let x: f64 = tokens[i + 3].parse().unwrap_or(0.0);
                let y: f64 = tokens[i + 4].parse().unwrap_or(0.0);
                let (x0, y0) = pos;
                for step in 1..=BEZIER_STEPS {
                    let t = step as f64 / BEZIER_STEPS as f64;
                    let u = 1.0 - t;
                    let px = u * u * x0 + 2.0 * u * t * cx + t * t * x;
                    let py = u * u * y0 + 2.0 * u * t * cy + t * t * y;
                    current.push((px, py));
                }
                pos = (x, y);
                i += 5;
            }
            "Z" | "z" => {
                if !current.is_empty() {
                    subpaths.push(std::mem::take(&mut current));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if !current.is_empty() {
        subpaths.push(current);
    }
    subpaths
}

fn point_in_polygon(x: f64, y: f64, ring: &[(f64, f64)]) -> bool {
    if ring.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut prev = ring[ring.len() - 1];
    for &curr in ring {
        if (curr.1 > y) != (prev.1 > y) {
            let x_cross = prev.0 + (y - prev.1) * (curr.0 - prev.0) / (curr.1 - prev.1);
            if x < x_cross {
                inside = !inside;
            }
        }
        prev = curr;
    }
    inside
}

fn sample_layers(layers: &[SvgLayer], x: f64, y: f64) -> Option<SvgInk> {
    for layer in layers.iter().rev() {
        let mut inside = false;
        for ring in &layer.subpaths {
            if point_in_polygon(x, y, ring) {
                inside = !inside;
            }
        }
        if inside {
            return Some(layer.ink);
        }
    }
    None
}

fn rasterize_dark_icon(svg: &str) -> Vec<String> {
    const VIEWBOX_MIN: f64 = 4.0;
    const VIEWBOX_SPAN: f64 = 56.0;
    const SUBSAMPLES: usize = 4;
    let width = langspan::tui::logo::LOGO_WIDTH;
    let height = langspan::tui::logo::LOGO_PIXEL_HEIGHT;
    let mut layers = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<path") {
        rest = &rest[start..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..=end];
        if let (Some(d), Some(fill)) = (parse_attr(tag, "d"), parse_attr(tag, "fill"))
            && let Some(ink) = SvgInk::from_hex(fill)
        {
            layers.push(SvgLayer {
                ink,
                subpaths: parse_path(d),
            });
        }
        rest = &rest[end + 1..];
    }

    let threshold = (SUBSAMPLES * SUBSAMPLES) / 2;
    let mut rows = Vec::with_capacity(height);
    for py in 0..height {
        let mut row = String::with_capacity(width);
        for px in 0..width {
            let mut counts = [0usize; 3];
            for sy in 0..SUBSAMPLES {
                let y = VIEWBOX_MIN
                    + ((py as f64 + (sy as f64 + 0.5) / SUBSAMPLES as f64) / height as f64)
                        * VIEWBOX_SPAN;
                for sx in 0..SUBSAMPLES {
                    let x = VIEWBOX_MIN
                        + ((px as f64 + (sx as f64 + 0.5) / SUBSAMPLES as f64) / width as f64)
                            * VIEWBOX_SPAN;
                    if let Some(ink) = sample_layers(&layers, x, y) {
                        let slot = match ink {
                            SvgInk::WarmWhite => 0,
                            SvgInk::Coral => 1,
                            SvgInk::Slate => 2,
                        };
                        counts[slot] += 1;
                    }
                }
            }
            let covered = counts[0] + counts[1] + counts[2];
            if covered < threshold {
                row.push('.');
            } else {
                let winner = [
                    (counts[2], SvgInk::Slate),
                    (counts[1], SvgInk::Coral),
                    (counts[0], SvgInk::WarmWhite),
                ]
                .into_iter()
                .max_by_key(|(count, _)| *count)
                .map_or(SvgInk::WarmWhite, |(_, ink)| ink);
                row.push(winner.to_char());
            }
        }
        rows.push(row);
    }
    rows
}

#[test]
fn checked_in_logo_matches_deterministic_svg_rasterization() {
    let svg = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/assets/brand/langspan-icon-dark.svg"),
    )
    .unwrap();
    for fill in ["#F4F3EF", "#D87859", "#A1A1AA"] {
        assert!(svg.contains(fill), "missing {fill} in dark icon SVG");
    }
    let regenerated = rasterize_dark_icon(&svg);
    let expected: Vec<String> = langspan::tui::logo::ICON_GRID
        .iter()
        .map(|row| (*row).to_owned())
        .collect();
    assert_eq!(
        regenerated, expected,
        "ICON_GRID drifted from dark icon SVG"
    );
}
