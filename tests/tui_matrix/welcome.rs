use super::support::{self, terminal::Session};
use std::process::Command;
use std::time::{Duration, Instant};

fn wait_for(session: &mut Session, parser: &mut vt100::Parser, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(12);
    while !parser.screen().contents().contains(needle) || !session.out.ends_with(b"?25l") {
        assert!(Instant::now() < deadline, "{}", parser.screen().contents());
        let start = session.out.len();
        assert!(session.pump(Duration::from_millis(30)));
        let bytes = &session.out[start..];
        parser.process(bytes);
        if session.out[start.saturating_sub(3)..]
            .windows(4)
            .any(|w| w == b"\x1b[6n")
        {
            let (y, x) = parser.screen().cursor_position();
            session.send(format!("\x1b[{};{}R", y + 1, x + 1).as_bytes());
        }
    }
}

fn input_flow(session: &mut Session, parser: &mut vt100::Parser, prompt: u16) {
    let screen = parser.screen();
    let (rows, cols) = screen.size();
    let before = screen.contents();
    let hint = "? for shortcuts";
    let hint_col = (0..cols)
        .find(|&x| screen.cell(prompt + 2, x).unwrap().contents() == "?")
        .unwrap();
    for x in hint_col..hint_col + hint.len() as u16 {
        assert!(screen.cell(prompt + 2, x).unwrap().dim());
    }
    assert!(screen.cell(prompt, 4).unwrap().dim());
    session.send(b"review input");
    wait_for(session, parser, "│ > review input");
    let screen = parser.screen();
    assert!(!screen.cell(prompt, 4).unwrap().dim());
    let golden = if cols == 80 {
        include_str!("../tui_frames/input-80x24.txt")
    } else {
        include_str!("../tui_frames/input-120x40.txt")
    };
    let shown = screen
        .rows(0, cols)
        .map(|row| row.trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        shown.trim_end_matches('\n'),
        golden.trim_end_matches('\n'),
        "{cols}x{rows}"
    );
    session.send(b"\x1b");
    wait_for(session, parser, "│ > Say what you want built");
    assert_eq!(parser.screen().contents(), before);
    assert!(parser.screen().cell(prompt, 4).unwrap().dim());
}

fn start(cols: u16, rows: u16, theme: &str) -> (std::path::PathBuf, Session, vt100::Parser) {
    let base = support::scratch_dir("welcome");
    let repo = base.join("sample-repo");
    std::fs::create_dir(&repo).unwrap();
    let mut command = Command::new("sh");
    support::in_home(&mut command, &base)
        .current_dir(&repo)
        .env("COLORFGBG", theme)
        .env_remove("NO_COLOR")
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .args([
            "-c",
            "printf '\\033[999;1Hprior shell output\\n'; exec \"$1\" --home \"$2\"",
            "sh",
        ])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .arg(&base);
    if theme == "0;15" {
        command.env("LANGSPAN_NO_ANIMATION", "1");
    } else {
        command.env_remove("LANGSPAN_NO_ANIMATION");
    }
    let mut session = Session::lead(&command, rows, cols);
    let mut parser = vt100::Parser::new(rows, cols, 512);
    wait_for(&mut session, &mut parser, "? for shortcuts");
    (base, session, parser)
}

fn welcome(cols: u16, rows: u16, theme: &str) {
    let (_, mut session, mut parser) = start(cols, rows, theme);
    let shown = parser
        .screen()
        .rows(0, cols)
        .map(|row| row.trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n");
    eprintln!("{cols}x{rows} COLORFGBG={theme}\n{shown}");
    assert!(
        shown.contains("LangSpan") && shown.contains("Say what you want built."),
        "{shown}"
    );
    assert!(!shown.contains("prior shell output"));
    assert!(!parser.screen().alternate_screen());
    assert!(!session.out.windows(6).any(|seq| seq == b"?1049h"));
    parser.screen_mut().set_scrollback(512);
    assert!(parser.screen().contents().contains("prior shell output"));
    parser.screen_mut().set_scrollback(0);
    let golden = if cols == 80 {
        include_str!("../tui_frames/welcome-80x24.txt")
    } else {
        include_str!("../tui_frames/welcome-120x40.txt")
    };
    assert_eq!(shown.split('\n').count(), usize::from(rows));
    assert_eq!(
        shown.trim_end_matches('\n'),
        golden.strip_suffix('\n').unwrap()
    );
    let (primary, slate) = match theme {
        "0;15" => (vt100::Color::Rgb(21, 21, 19), vt100::Color::Rgb(63, 62, 68)),
        "15;0" => (
            vt100::Color::Rgb(244, 243, 239),
            vt100::Color::Rgb(161, 161, 170),
        ),
        _ => panic!("unknown theme {theme}"),
    };
    let coral = vt100::Color::Rgb(216, 120, 89);
    let logo_rows = langspan::tui::logo::LOGO_ROWS as u16;
    let mut saw_coral = false;
    for y in 0..rows {
        for x in 0..cols {
            let cell = parser.screen().cell(y, x).unwrap();
            if y < logo_rows {
                assert!([vt100::Color::Default, primary, coral, slate].contains(&cell.fgcolor()));
                assert!([vt100::Color::Default, primary, coral, slate].contains(&cell.bgcolor()));
                saw_coral |= cell.fgcolor() == coral || cell.bgcolor() == coral;
            } else {
                assert!([vt100::Color::Default, coral].contains(&cell.fgcolor()));
                assert_eq!(cell.bgcolor(), vt100::Color::Default);
            }
        }
    }
    assert!(saw_coral);

    session.send(b"/help\r");
    wait_for(&mut session, &mut parser, "Tab complete");
    for event in 0..rows {
        let command = format!("/flow-{event}");
        session.send(format!("{command}\r").as_bytes());
        wait_for(
            &mut session,
            &mut parser,
            &format!("Unknown command {command} ·"),
        );
        wait_for(&mut session, &mut parser, "? for shortcuts");
        let lines: Vec<_> = parser.screen().rows(0, cols).collect();
        let reply = lines
            .iter()
            .position(|row| row.contains(&format!("Unknown command {command} ·")))
            .unwrap();
        let footer = usize::from(rows) - 1;
        assert!(lines[footer - 4].contains("No agents yet"));
        assert!(lines[footer - 3].starts_with('╭'));
        assert!(lines[footer].contains("? for shortcuts"));
        assert!(
            lines[reply + 1..footer - 4]
                .iter()
                .all(|row| row.trim().is_empty())
        );
        if event == 0 {
            let golden = if cols == 80 {
                include_str!("../tui_frames/flow-80x24.txt")
            } else {
                include_str!("../tui_frames/flow-120x40.txt")
            };
            let shown = lines
                .iter()
                .map(|row| row.trim_end())
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(
                shown.trim_end_matches('\n'),
                golden.strip_suffix('\n').unwrap()
            );
            assert!(reply + 1 < footer - 4);
            input_flow(&mut session, &mut parser, rows - 3);
        }
    }
    assert!(
        parser
            .screen()
            .rows(0, cols)
            .last()
            .unwrap()
            .contains("? for shortcuts"),
        "{}",
        parser.screen().contents()
    );
    assert!(
        !parser
            .screen()
            .contents()
            .contains("Unknown command /flow-0 ·")
    );
    let mut history = parser.screen().clone();
    assert!((1..=512).any(|offset| {
        history.set_scrollback(offset);
        history.contents().contains("Unknown command /flow-0 ·")
    }));
    session.send(b"\x03");
}

#[test]
fn welcome_light_80x24() {
    welcome(80, 24, "0;15");
}

#[test]
fn welcome_light_120x40() {
    welcome(120, 40, "0;15");
}

#[test]
fn welcome_dark_80x24() {
    welcome(80, 24, "15;0");
}

#[test]
fn welcome_dark_120x40() {
    welcome(120, 40, "15;0");
}

#[test]
fn gutter_activity_interrupts_a_pending_command() {
    use std::os::unix::fs::PermissionsExt;

    for (cols, rows) in [(80, 24), (120, 40)] {
        for theme in ["0;15", "15;0"] {
            let (home, mut session, mut parser) = start(cols, rows, theme);

            let command = format!("/{}", "a".repeat(cols as usize));
            session.send(format!("{command}\r").as_bytes());
            wait_for(&mut session, &mut parser, "Type / for commands");
            let state = home.join(".local/state/langspan");
            std::fs::create_dir_all(&state).unwrap();
            std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
            let socket = state.join("daemon.sock");
            let _stalled = std::os::unix::net::UnixListener::bind(&socket).unwrap();
            std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).unwrap();
            session.send(b"/status\r");
            wait_for(&mut session, &mut parser, "esc to interrupt");
            let shown = parser
                .screen()
                .rows(0, cols)
                .map(|row| row.trim_end().to_owned())
                .collect::<Vec<_>>()
                .join("\n");
            let golden = if cols == 80 {
                include_str!("../tui_frames/activity-80x24.txt")
            } else {
                include_str!("../tui_frames/activity-120x40.txt")
            };
            assert_eq!(
                shown.trim_end(),
                golden.trim_end(),
                "{cols}x{rows} theme {theme}"
            );
            let y = shown
                .lines()
                .position(|line| line.contains("esc to interrupt"))
                .unwrap() as u16;
            assert_eq!(
                parser.screen().cell(y, 0).unwrap().fgcolor(),
                vt100::Color::Rgb(216, 120, 89)
            );
            if theme == "15;0" {
                wait_for(&mut session, &mut parser, "◇ Running");
            }
            wait_for(&mut session, &mut parser, "Running · 1s · esc to interrupt");
            if theme == "0;15" {
                assert_eq!(parser.screen().cell(y, 0).unwrap().contents(), "◆");
            }
            session.send(b"\x1b");
            wait_for(&mut session, &mut parser, "◆ Interrupted");
            assert!(!parser.screen().contents().contains("esc to interrupt"));
            session.send(b"\x03");
        }
    }
}

#[test]
fn welcome_opens_without_folder_name_from_a_deleted_working_directory() {
    let base = support::scratch_dir("welcome-deleted-cwd");
    let repo = base.join("gone-repo");
    std::fs::create_dir(&repo).unwrap();
    let mut command = Command::new("sh");
    support::in_home(&mut command, &base)
        .current_dir(&repo)
        .env("COLORFGBG", "15;0")
        .env_remove("NO_COLOR")
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TERM", "xterm-256color")
        .args(["-c", "rmdir \"$3\"; exec \"$1\" --home \"$2\"", "sh"])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .arg(&base)
        .arg(&repo);
    let mut session = Session::lead(&command, 24, 80);
    let mut parser = vt100::Parser::new(24, 80, 512);
    wait_for(&mut session, &mut parser, "? for shortcuts");
    let rows: Vec<_> = parser
        .screen()
        .rows(0, 80)
        .map(|row| row.trim_end().to_owned())
        .collect();
    let logo_rows = langspan::tui::logo::LOGO_ROWS;
    let banner = rows[..logo_rows].join("\n");
    assert!(banner.contains("LangSpan"), "{banner}");
    assert!(banner.contains("Say what you want built."), "{banner}");
    assert!(banner.contains("Your agents split the work."), "{banner}");
    assert!(banner.contains("/ for commands"), "{banner}");
    assert_eq!(
        rows[logo_rows..logo_rows + 2],
        ["", ""],
        "{}",
        rows.join("\n")
    );
    assert!(!rows.join("\n").contains("gone-repo"));
    session.send(b"\x03\x03");
}
