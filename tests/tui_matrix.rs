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

#[cfg(unix)]
mod support;

#[cfg(unix)]
#[test]
#[ignore = "leads a terminal session for the tests here"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("no {role} stand-in here"));
}

#[cfg(unix)]
mod story {
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::support;
    use support::terminal::{Session, plain};

    const READY: &str = "? for shortcuts";
    const RAW: [&str; 11] = [
        "session seen",
        "session registered",
        "context added",
        "swarm join observed",
        "branch observed",
        "disk observed",
        "scan recovered",
        "turn renewed",
        "lease granted",
        "briefing delivered",
        "write refused",
    ];

    fn squash(text: &str) -> String {
        text.split_whitespace().collect()
    }

    fn has(shown: &str, text: &str) -> bool {
        squash(shown).contains(&squash(text))
    }

    struct Tui {
        session: Session,
        answered: usize,
    }

    impl Tui {
        fn open(command: &Command) -> Self {
            Self {
                session: Session::lead(command, 30, 100),
                answered: 0,
            }
        }

        fn shown(&self) -> String {
            plain(&self.session.out)
        }

        fn until(&mut self, needle: &str) -> String {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                while let Some(at) = self.session.out[self.answered..]
                    .windows(4)
                    .position(|w| w == b"\x1b[6n")
                {
                    self.answered += at + 4;
                    self.session.send(b"\x1b[1;1R");
                }
                let shown = self.shown();
                if has(&shown, needle) {
                    return shown;
                }
                assert!(Instant::now() < deadline, "did not see {needle:?}\n{shown}");
                assert!(
                    self.session.pump(Duration::from_millis(100)),
                    "exited before {needle:?}\n{shown}"
                );
            }
        }

        fn quit(mut self) -> String {
            self.session.send(b"\x03");
            let deadline = Instant::now() + Duration::from_secs(5);
            while !self.session.exited() && Instant::now() < deadline {
                self.session.pump(Duration::from_millis(100));
            }
            self.shown()
        }
    }

    fn tui(home: &Path, dir: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, home)
            .current_dir(dir)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("NO_COLOR", "1")
            .env("TERM", "xterm-256color")
            .arg("--home")
            .arg(home);
        command
    }

    fn cli(home: &Path, state: &Path, args: &[&str]) -> String {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, home)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(state)
            .args(args);
        let out = command.output().unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    fn daemon(home: &Path, state: &Path) -> support::Owned {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, home)
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(state)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut daemon = support::Owned::spawn(&mut command);
        support::wait_for("story daemon", support::DAEMON_START_HANG, || {
            match (
                state.join("daemon.sock").exists(),
                daemon.child().try_wait(),
            ) {
                (true, _) => Ok(()),
                (false, Ok(Some(_))) => Err("daemon exited before its socket".into()),
                _ => Err("socket not ready yet".into()),
            }
        });
        daemon
    }

    fn lease_id(admitted: &str) -> String {
        let (_, rest) = admitted
            .split_once("\"lease_id\":\"")
            .unwrap_or_else(|| panic!("no lease in {admitted}"));
        rest.split('"').next().unwrap_or_default().to_owned()
    }

    fn hex_run(text: &str) -> Option<String> {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .find(|word| {
                word.len() >= 8
                    && word.chars().all(|c| c.is_ascii_hexdigit())
                    && word.chars().any(|c| c.is_ascii_digit())
                    && word.chars().any(|c| c.is_ascii_alphabetic())
            })
            .map(str::to_owned)
    }

    fn after(shown: &str, head: &str) -> String {
        let shown = squash(shown);
        let at = (shown.rfind(&squash(head))).unwrap_or_else(|| panic!("no {head:?} in\n{shown}"));
        let rest = &shown[at..];
        let end = rest[3..].find(['⏺', '╭']).map_or(rest.len(), |end| end + 3);
        rest[..end].to_owned()
    }

    #[test]
    fn a_two_agent_same_file_story_reads_as_people_would_say_it() {
        let base = support::socket_fits(support::scratch_dir("tui-feed-story"));
        let home = base.join("home");
        let repo = base.join("repo");
        fs_setup(&home, &repo);
        let repo = std::fs::canonicalize(&repo).unwrap();
        let state = home.join(".local/state/langspan");
        let mut daemon = daemon(&home, &state);
        let (claude, codex) = (
            "claude-code.f1e66ebf-1c2d-4e5f-8a9b-0c1d2e3f4a5b",
            "codex.b2c3d4e5-6f70-4182-93a4-b5c6d7e8f901",
        );
        cli(
            &home,
            &state,
            &[
                "workspace",
                "add",
                "w1",
                repo.to_str().unwrap(),
                "--request-id",
                "r-ws",
            ],
        );
        let mut tui_session = Tui::open(&tui(&home, &repo));
        tui_session.until(READY);
        cli(
            &home,
            &state,
            &["session", "start", claude, "w1", "--request-id", "r-s1"],
        );
        cli(
            &home,
            &state,
            &["session", "start", codex, "w1", "--request-id", "r-s2"],
        );
        let admitted = cli(
            &home,
            &state,
            &[
                "admit",
                claude,
                "src/theme.css",
                "--ttl-ms",
                "60000",
                "--request-id",
                "r-a1",
            ],
        );
        tui_session.until("Claude Code working on src/theme.css");
        cli(
            &home,
            &state,
            &["admit", codex, "src/theme.css", "--request-id", "r-a2"],
        );
        tui_session.until("Codex is waiting");
        tui_session.session.send(b"/why Codex\r");
        let why = tui_session.until("It resumes when that edit finishes");
        cli(
            &home,
            &state,
            &[
                "complete",
                claude,
                &lease_id(&admitted),
                "--request-id",
                "r-c1",
            ],
        );
        cli(
            &home,
            &state,
            &[
                "admit",
                codex,
                "src/theme.css",
                "--ttl-ms",
                "60000",
                "--request-id",
                "r-a3",
            ],
        );
        tui_session.until("Codex resumed");
        let shown = tui_session.quit();
        daemon.stop();

        for raw in RAW {
            assert!(!has(&shown, raw), "raw event {raw:?} in the feed\n{shown}");
        }
        assert_eq!(hex_run(&shown), None, "a hex id without a name\n{shown}");
        let answer = after(
            &why,
            "Codex is waiting: Claude Code is editing src/theme.css",
        );
        assert!(answer.matches('⎿').count() < 3, "{answer}");
        assert!(answer.chars().count() <= 3 * 90, "{answer}");
        assert_eq!(hex_run(&answer), None, "{answer}");
        assert!(!has(&why, "coordination data"), "{why}");
        assert!(!has(&why, "langspan brief"), "{why}");
        assert!(!has(&shown, "src/theme.css, src/theme.css"), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }

    fn fs_setup(home: &Path, repo: &Path) {
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude/settings.json"),
            r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/theme.css"), "body {}\n").unwrap();
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .arg(repo)
                .status()
                .unwrap()
                .success()
        );
    }

    #[test]
    fn setup_names_files_under_home_with_a_tilde_and_one_short_line() {
        let base = support::scratch_dir("tui-feed-setup");
        let home = base.join("home");
        std::fs::create_dir_all(home.join(".grok")).unwrap();
        let mut tui_session = Tui::open(&tui(&home, &base));
        tui_session.until("Connect them?");
        tui_session.session.send(b"\r");
        tui_session.until("Connected Grok Build");
        let shown = tui_session.quit();
        let home = home.to_string_lossy().into_owned();
        assert!(!has(&shown, &home), "{shown}");
        assert!(has(&shown, "~/.grok/"), "{shown}");
        let sentence = after(&shown, "Run your agents in one checkout");
        let sentence = sentence
            .split_once('.')
            .map_or(&*sentence, |(head, _)| head);
        assert!(sentence.chars().count() <= 70, "{sentence}\n{shown}");
        assert!(!has(&shown, "A worktree per agent works too"), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
