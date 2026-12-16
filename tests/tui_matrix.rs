use std::{fs, path::PathBuf, process::Command};

#[path = "support/scratch.rs"]
mod scratch;

use langspan::tui::{App, fixtures, frame};

#[test]
fn the_committed_recording_shows_one_wait_one_pause_then_both_resume() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/assets/recordings");
    let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap();
    let tape = read("story.tape");
    assert!(
        tape.contains("Output docs/assets/recordings/story.gif"),
        "{tape}"
    );
    assert!(
        tape.contains("Set Columns 80") && tape.contains("Set Rows 24"),
        "{tape}"
    );
    assert!(fs::metadata(dir.join("story.gif")).unwrap().len() > 0);
    let playback = read("playback.sh");
    let beats = [
        ("05-map-same-file-80x24.txt", "same file ──✗ [◐ Grok Build]"),
        (
            "06-map-breaking-change-80x24.txt",
            "Breaking change prevented: Codex paused",
        ),
        (
            "08-progress-resumed-80x24.txt",
            "Both waiting tools resumed.",
        ),
    ];
    let mut at = 0;
    for (frame, beat) in beats {
        let found = playback[at..]
            .find(&format!("cat {frame}"))
            .unwrap_or_else(|| panic!("{frame} out of order in playback.sh"));
        at += found;
        assert!(read(frame).contains(beat), "{frame}: {beat}");
    }
    assert!(read("08-progress-resumed-80x24.txt").contains("· 0 waiting"));
}

fn shown(name: &str, mut app: App) -> App {
    app.fixture = fixtures::all().iter().position(|f| f.name == name).unwrap();
    app
}

fn fixture(name: &str) -> App {
    shown(name, App::default())
}

fn no_color() -> App {
    shown("steady-swarm", App::with_env(Some("1")))
}

fn coordinator_down() -> App {
    let mut app = fixture("empty");
    app.unavailable = true;
    app
}

fn frames() -> Vec<(&'static str, App, u16, u16)> {
    vec![
        ("steady-100x30", fixture("steady-swarm"), 100, 30),
        ("steady-80x24", fixture("steady-swarm"), 80, 24),
        ("steady-60x24", fixture("steady-swarm"), 60, 24),
        ("bad-day-80x24", fixture("bad-day"), 80, 24),
        ("empty-80x24", fixture("empty"), 80, 24),
        ("no-color-80x24", no_color(), 80, 24),
        ("coordinator-down-80x24", coordinator_down(), 80, 24),
    ]
}

#[test]
fn inline_frames_match_their_locked_renders() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/tui_frames");
    let lock = std::env::var_os("LANGSPAN_LOCK_FRAMES").is_some();
    for (name, app, columns, rows) in frames() {
        let shown = frame(&app, columns, rows);
        assert!(
            shown.lines().count() <= usize::from(rows),
            "{name}\n{shown}"
        );
        assert!(
            shown
                .lines()
                .all(|line| line.chars().count() <= usize::from(columns)),
            "{name}\n{shown}"
        );
        assert!(shown.contains("? for shortcuts"), "{name}\n{shown}");
        assert!(
            shown.contains("╭─") && shown.contains("│ > "),
            "{name}\n{shown}"
        );
        let path = dir.join(format!("{name}.txt"));
        if lock {
            fs::create_dir_all(&dir).unwrap();
            fs::write(&path, &shown).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap_or_default(),
            shown,
            "{name} differs from tests/tui_frames; rerun with LANGSPAN_LOCK_FRAMES=1 and review the diff"
        );
    }
}

#[test]
fn no_color_and_color_render_the_same_text() {
    let color = frame(&fixture("steady-swarm"), 80, 24);
    assert_eq!(color, frame(&no_color(), 80, 24));
}

#[test]
fn the_coordinator_down_frame_says_how_to_check_it() {
    let shown = frame(&coordinator_down(), 80, 24);
    assert!(
        shown.contains("LangSpan's coordinator is not running · /doctor checks it"),
        "{shown}"
    );
}

#[test]
fn every_slash_command_names_a_real_subcommand() {
    let temp = scratch::scratch_dir("slash-argv");
    let home = temp.join("home");
    let state = temp.join("state");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&state).unwrap();
    for argv in [
        vec!["status"],
        vec![
            "brief",
            "claude-code.missing",
            "--request-id",
            "tui-why-1-1",
        ],
        vec!["swarm", "stop"],
        vec!["setup"],
        vec!["doctor"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .args(&argv)
            .env("HOME", &home)
            .env("LANGSPAN_STATE_DIR", &state)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("NO_COLOR", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !said.contains("unknown or incomplete command")
                && !said.contains("requires --request-id")
                && !said.starts_with("usage:"),
            "{argv:?}: {said}"
        );
    }
    fs::remove_dir_all(temp).unwrap();
}
