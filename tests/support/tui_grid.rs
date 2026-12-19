use crate::support::terminal::{self, Session};
use std::{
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
}
