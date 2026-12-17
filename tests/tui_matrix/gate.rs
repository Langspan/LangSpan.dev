use super::{Story, daemon, fs_setup, support, tui};
use std::{fs, path::Path, process::Command, time::{Duration, Instant}};
use support::terminal::{self, Session};

struct Grid {
    session: Session,
    parser: vt100::Parser,
    tail: [u8; 4],
}

impl Grid {
    fn open(cmd: &Command, rows: u16, cols: u16) -> Self {
        Self {
            session: Session::lead_as("session", cmd, true, rows, cols),
            parser: vt100::Parser::new(rows, cols, 512),
            tail: [0; 4],
        }
    }

    #[track_caller]
    fn until(&mut self, label: &str, ready: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let shown = self.parser.screen().contents();
            if ready(&shown) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(terminal::readable(&self.session.master, left), "waiting for {label}\n{shown}");
            let bytes = terminal::read_chunk(&mut self.session.master)
                .unwrap_or_else(|| panic!("exited before {label}\n{shown}"));
            for byte in bytes {
                self.parser.process(&[byte]);
                self.tail.rotate_left(1);
                self.tail[3] = byte;
                if &self.tail == b"\x1b[6n" {
                    let (y, x) = self.parser.screen().cursor_position();
                    self.session.send(format!("\x1b[{};{}R", y + 1, x + 1).as_bytes());
                }
            }
            assert!(Instant::now() < deadline, "waiting for {label}\n{shown}");
        }
    }

    fn see(&mut self, needle: &str) {
        self.until(needle, |s| s.contains(needle));
    }

    fn snapshot(&self, name: &str) {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let lines: Vec<_> = screen.rows(0, cols).collect();
        let status = lines.iter().position(|s| s.contains("? for shortcuts")).unwrap();
        assert!(status >= 3 && lines[status-1].starts_with('╰') && lines[status-2].contains("│ > ") && lines[status-3].starts_with('╭'), "{lines:?}");
        assert!(!screen.alternate_screen());
        assert!(!screen.contents().contains(['✻','✶','✳']));
        for (row, line) in lines.iter().enumerate() {
            assert!(!screen.row_wrapped(row as u16), "{name} overflows row {row}: {line}");
        }
        let shown = lines.join("\n") + "\n";
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/tui/{name}-{cols}x{rows}.txt"));
        assert_eq!(fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}\n{shown}",path.display())), shown, "{name}");
    }
}

fn desktop(home: &Path, repo: &Path, theme: &str) -> Command {
    let bin = home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    for tool in ["launchctl", "systemctl"] {
        support::write_executable(bin.join(tool), "#!/bin/sh\ncase \"$1 $2\" in 'print '*|'--user is-active') exit 1;; esac\nexit 0\n");
    }
    let mut cmd = tui(home, repo);
    cmd.env("PATH", support::launch_path(&bin))
        .env_remove("NO_COLOR")
        .env("COLORFGBG", theme);
    cmd
}

fn matrix(rows: u16, cols: u16, theme: &str) {
    let base = support::scratch_dir("qg");
    let home = base.join("home");
    let repo = base.join("repo");
    fs_setup(&home, &repo);
    let story = Story {state: home.join(".local/state/langspan"), repo: repo.canonicalize().unwrap()};
    let _daemon = daemon(&home, &story.state);
    let mut grid = Grid::open(&desktop(&home, &repo, theme), rows, cols);
    grid.see("? for shortcuts");
    grid.snapshot("workspace");
    grid.session.send(b"/");
    grid.see("why an agent is waiting");
    grid.snapshot("slash");
    grid.session.send(b"\x1b");
    grid.until("menu dismissed", |s| !s.contains("why an agent is waiting"));
    story.claude("UserPromptSubmit", "", "start");
    grid.see("Claude Code");
    assert_eq!(story.codex("PreToolUse", "edit"), "admitted");
    grid.until("working feed and row", |s| s.contains("Codex working on src/theme.css") && s.contains("● Codex"));
    grid.snapshot("stream");
    assert_eq!(story.claude("PreToolUse", "Write", "hold"), "denied");
    grid.until("waiting feed and row", |s| s.contains("Claude Code is waiting:") && s.contains("◐ Claude Code"));
    grid.snapshot("held");
    grid.session.send(b"/why Claude Code\r");
    grid.see("It resumes when that edit finishes.");
    grid.snapshot("why");
    if cols == 120 {
        terminal::resize(&grid.session.master, 24, 80);
        grid.parser.screen_mut().set_size(24, 80);
    }
    assert_eq!(story.codex("PostToolUse", "edit"), "observed");
    assert_eq!(story.claude("PreToolUse", "Write", "retry"), "admitted");
    grid.see("Claude Code resumed");
    grid.session.send(b"\x03");
    support::wait_until("clean exit", Duration::from_secs(5), || grid.session.exited());
    assert!(grid.session.child.child().wait().unwrap().success());
}

#[test]
fn dark_80x24() { matrix(24,80,"15;0"); }
#[test]
fn light_80x24() { matrix(24,80,"0;15"); }
#[test]
fn dark_120x40() { matrix(40,120,"15;0"); }
#[test]
fn light_120x40() { matrix(40,120,"0;15"); }
