use crate::support::terminal::{self, Session};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

pub(crate) struct Grid {
    pub(crate) session: Session,
    pub(crate) parser: vt100::Parser,
    tail: [u8; 4],
}

impl Grid {
    pub(crate) fn open(cmd: &Command, rows: u16, cols: u16) -> Self {
        Self {
            session: Session::lead_as("session", cmd, true, rows, cols),
            parser: vt100::Parser::new(rows, cols, 512),
            tail: [0; 4],
        }
    }

    #[track_caller]
    pub(crate) fn until(&mut self, label: &str, ready: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let shown = self.parser.screen().contents();
            if (&self.tail == b"?25l" || !self.parser.screen().hide_cursor()) && ready(&shown) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                terminal::readable(&self.session.master, left),
                "waiting for {label}\n{shown}"
            );
            let bytes = terminal::read_chunk(&mut self.session.master)
                .unwrap_or_else(|| panic!("exited before {label}\n{shown}"));
            for byte in bytes {
                self.parser.process(&[byte]);
                self.tail.rotate_left(1);
                self.tail[3] = byte;
                if &self.tail == b"\x1b[6n" {
                    let (y, x) = self.parser.screen().cursor_position();
                    self.session
                        .send(format!("\x1b[{};{}R", y + 1, x + 1).as_bytes());
                }
            }
            assert!(Instant::now() < deadline, "waiting for {label}\n{shown}");
        }
    }

    pub(crate) fn see(&mut self, needle: &str) {
        self.until(needle, |s| s.contains(needle));
    }

    pub(crate) fn snapshot(&self, name: &str) {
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
        } else {
            let status = lines
                .iter()
                .position(|s| s.contains("? for shortcuts"))
                .unwrap();
            assert!(
                status >= 3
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
        assert_eq!(
            fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}\n{shown}", path.display())),
            shown,
            "{name}"
        );
    }
}
