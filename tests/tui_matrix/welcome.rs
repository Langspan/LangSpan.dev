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

fn welcome(cols: u16, rows: u16, theme: &str) {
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
        .args([
            "-c",
            "printf '\\033[999;1Hprior shell output\\n'; exec \"$1\" --home \"$2\"",
            "sh",
        ])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .arg(&base);
    let mut session = Session::lead(&command, rows, cols);
    let mut parser = vt100::Parser::new(rows, cols, 512);
    wait_for(&mut session, &mut parser, "? for shortcuts");
    let shown = parser
        .screen()
        .rows(0, cols)
        .map(|row| row.trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n");
    eprintln!("{cols}x{rows} COLORFGBG={theme}\n{shown}");
    assert!(
        shown.starts_with('╭') && shown.contains("◆ LangSpan"),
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
    let coral = vt100::Color::Rgb(216, 120, 89);
    for y in 0..rows {
        for x in 0..cols {
            let cell = parser.screen().cell(y, x).unwrap();
            assert!([vt100::Color::Default, coral].contains(&cell.fgcolor()));
            assert_eq!(cell.bgcolor(), vt100::Color::Default);
        }
    }
    assert_eq!(parser.screen().cell(1, 2).unwrap().fgcolor(), coral);
    session.send(b"3");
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
        assert!(lines[reply + 1].contains("No agents yet"));
        assert!(lines[reply + 2].starts_with('╭'));
        assert!(lines[reply + 5].contains("? for shortcuts"));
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
            assert!(reply + 6 < usize::from(rows));
            assert!(lines[reply + 6..].iter().all(|row| row.trim().is_empty()));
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
    assert_eq!(
        rows[..4],
        [
            "╭────────────────────╮",
            "│ ◆ LangSpan         │",
            "│ /help for commands │",
            "╰────────────────────╯",
        ],
        "{}",
        rows.join("\n")
    );
    assert!(!rows.join("\n").contains("gone-repo"));
    session.send(b"\x03\x03");
}
