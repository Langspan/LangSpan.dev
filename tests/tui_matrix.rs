use std::{fs, path::PathBuf, process::Command, time::Duration};

mod support;

#[cfg(unix)]
#[path = "support/tui_grid.rs"]
mod tui_grid;

#[cfg(unix)]
#[path = "tui_matrix/welcome.rs"]
mod welcome;

use langspan::tui::{App, fixtures, frame};

#[test]
fn the_committed_recording_drives_the_real_binary_through_the_story() {
    let dir = recordings();
    let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap();
    let tape = read("story.tape");
    for line in [
        "Output docs/assets/recordings/story.gif",
        "Set Columns 100",
        "Set Rows 30",
        "Type \"source docs/assets/recordings/demo.sh\"",
    ] {
        assert!(tape.lines().any(|l| l == line), "{line}\n{tape}");
    }
    let beats = [
        "Type \"langspan\"",
        "Wait+Screen@20s /Say what you want built/",
        "Type@70ms \"add dark mode\"",
        "Wait+Screen@20s /Start a swarm on/",
        "Wait+Screen@30s /Connected Claude Code/",
        "Wait+Screen@60s /is waiting: /",
        "Up",
        "Right",
        "Enter",
        "Wait+Screen@20s /It resumes when that edit finishes/",
        "Wait+Screen@60s /Landed on main/",
    ];
    let mut at = 0;
    for beat in beats {
        at += tape[at..]
            .find(beat)
            .unwrap_or_else(|| panic!("{beat} missing or out of order\n{tape}"));
    }
    let demo = read("demo.sh");
    assert!(demo.contains("--bin langspan"), "{demo}");
    assert!(demo.contains("command langspan --home \"$HOME\""), "{demo}");
    let stand_in = read("stand-in.sh");
    assert!(stand_in.contains(".hooks[$e]"), "{stand_in}");
    assert!(
        !stand_in.contains("sed -i"),
        "the stand-in edit is not portable\n{stand_in}"
    );
    assert!(
        stand_in.contains("report resumed"),
        "the refused worker never records a later admission\n{stand_in}"
    );
    let names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|name| !name.ends_with(".txt")
            && !name.ends_with(".mp4")
            && name != "playback.sh"),
        "{names:?}"
    );
    let gif = fs::metadata(dir.join("story.gif")).unwrap().len();
    assert!(gif > 0 && gif < 3_000_000, "story.gif is {gif} bytes");
}

fn recordings() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/assets/recordings")
}

fn light_theme() -> &'static str {
    ":root {\n  --bg: #ffffff;\n}\n"
}

#[cfg(unix)]
struct Stop(Option<std::process::Child>);

#[cfg(unix)]
impl Drop for Stop {
    fn drop(&mut self) {
        self.done();
    }
}

#[cfg(unix)]
impl Stop {
    fn done(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let _ = Command::new("kill")
            .args(["-TERM", "--", &format!("-{}", child.id())])
            .status();
        let _ = child.wait();
    }
}

#[cfg(unix)]
fn spawn_stand_in(
    label: &str,
    member: &str,
    pre: &str,
    post: Option<&str>,
    sed_fails: bool,
) -> (PathBuf, std::process::Child) {
    use std::os::unix::process::CommandExt;
    let base = support::scratch_dir(&format!("stand-in-{label}"));
    fs::create_dir_all(base.join("work/src")).unwrap();
    fs::create_dir_all(base.join(".claude")).unwrap();
    fs::create_dir_all(base.join("bin")).unwrap();
    fs::write(base.join("work/src/theme.css"), light_theme()).unwrap();
    let pre_hook = serde_json::json!([{ "hooks": [{ "type": "command", "command": pre }] }]);
    let settings = match post {
        Some(post) => serde_json::json!({
            "hooks": {
                "PreToolUse": pre_hook,
                "PostToolUse": [{ "hooks": [{ "type": "command", "command": post }] }]
            }
        }),
        None => serde_json::json!({ "hooks": { "PreToolUse": pre_hook } }),
    };
    fs::write(base.join(".claude/settings.json"), settings.to_string()).unwrap();
    support::write_prewarmed_executable(base.join("bin/langspan"), "#!/bin/sh\nexit 1\n");
    if sed_fails {
        support::write_prewarmed_executable(base.join("bin/sed"), "#!/bin/sh\nexit 1\n");
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut search = vec![base.join("bin")];
    search.extend(std::env::split_paths(&path));
    let child = Command::new("sh")
        .arg(recordings().join("stand-in.sh"))
        .args(["--session-id", label])
        .current_dir(base.join("work"))
        .env("HOME", &base)
        .env("STORY_BASE", &base)
        .env("LANGSPAN_STATE_DIR", base.join("state"))
        .env("LANGSPAN_SWARM_MEMBER", member)
        .env("PATH", std::env::join_paths(search).unwrap())
        .process_group(0)
        .spawn()
        .unwrap();
    (base, child)
}

#[cfg(unix)]
fn run_member(
    label: &str,
    member: &str,
    pre: &str,
    post: Option<&str>,
    sed_fails: bool,
    limit: Duration,
) -> PathBuf {
    let (base, child) = spawn_stand_in(label, member, pre, post, sed_fails);
    let mut stop = Stop(Some(child));
    let attempt = base.join(format!("attempt-{member}"));
    support::wait_until(&format!("{label} finished the edit"), limit, || {
        attempt.exists()
    });
    stop.done();
    base
}

#[cfg(unix)]
#[test]
fn the_recordings_gate_passes_only_once_the_theme_is_dark() {
    let demo = fs::read_to_string(recordings().join("demo.sh")).unwrap();
    let printed = |file: &str| {
        let line = demo
            .lines()
            .find(|l| l.starts_with("printf '") && l.ends_with(&format!("' > {file}")))
            .unwrap_or_else(|| panic!("no printf to {file}\n{demo}"));
        line["printf '".len()..line.len() - format!("' > {file}").len()].replace("\\n", "\n")
    };
    let land: serde_json::Value = serde_json::from_str(&printed(".langspan/land.json")).unwrap();
    let gate: Vec<String> = serde_json::from_value(land["gate"].clone()).unwrap();
    let work = support::scratch_dir("story-gate");
    fs::create_dir_all(work.join("src")).unwrap();
    let passes = |css: &str| {
        fs::write(work.join("src/theme.css"), css).unwrap();
        Command::new(&gate[0])
            .args(&gate[1..])
            .current_dir(&work)
            .status()
            .unwrap()
            .success()
    };
    let light = printed("src/theme.css");
    assert!(!passes(&light), "{gate:?} passed the light theme");
    let stand_in = fs::read_to_string(recordings().join("stand-in.sh")).unwrap();
    assert!(
        stand_in.contains("s/--bg: #ffffff;/--bg: #0d1117;/"),
        "{stand_in}"
    );
    let base = run_member(
        "grant",
        "claude-2",
        "exit 0",
        Some("touch $STORY_BASE/posted"),
        false,
        Duration::from_secs(30),
    );
    let theme = fs::read_to_string(base.join("work/src/theme.css")).unwrap();
    assert!(
        passes(&theme),
        "{gate:?} failed the stand-in's theme\n{theme}"
    );
    assert_eq!(
        fs::read_to_string(base.join("attempt-claude-2")).unwrap(),
        "edited\n"
    );
    assert!(
        base.join("posted").is_file(),
        "the granted edit skipped PostToolUse"
    );
}

#[cfg(unix)]
#[test]
fn a_stand_in_writer_that_is_not_admitted_leaves_the_theme_alone() {
    let cases = [
        (
            "deny",
            r#"printf '{"hookSpecificOutput":{"permissionDecision":"deny"}}'"#,
            "claude-2 0 ",
        ),
        ("fail", "exit 1", "claude-2 1 "),
    ];
    for (name, hook, prefix) in cases {
        let base = run_member(name, "claude-2", hook, None, false, Duration::from_secs(15));
        let theme = fs::read_to_string(base.join("work/src/theme.css")).unwrap();
        assert_eq!(
            theme,
            light_theme(),
            "{name}: the stand-in wrote without admission"
        );
        assert_eq!(
            fs::read_to_string(base.join("attempt-claude-2")).unwrap(),
            "refused\n",
            "{name}"
        );
        let asked = fs::read_to_string(base.join("stand-in.log"))
            .unwrap()
            .lines()
            .find(|line| line.starts_with("claude-2 "))
            .unwrap()
            .to_owned();
        assert!(asked.starts_with(prefix), "{name}: {asked}");
    }
}

#[cfg(unix)]
#[test]
fn a_failed_edit_does_not_report_success() {
    let base = run_member(
        "sed-fails",
        "claude-2",
        "exit 0",
        Some("touch $STORY_BASE/posted"),
        true,
        Duration::from_secs(30),
    );
    assert_eq!(
        fs::read_to_string(base.join("work/src/theme.css")).unwrap(),
        light_theme()
    );
    assert_eq!(
        fs::read_to_string(base.join("attempt-claude-2")).unwrap(),
        "failed\n"
    );
    assert!(
        !base.join("posted").exists(),
        "PostToolUse ran after the edit failed"
    );
}

#[cfg(unix)]
#[test]
fn the_refused_stand_in_is_admitted_again() {
    let pre = r#"payload=$(cat); case "$payload" in *toolu_b1*) printf '%s' '{"hookSpecificOutput":{"permissionDecision":"deny"}}';; esac; exit 0"#;
    let base = run_member(
        "resume",
        "claude-3",
        pre,
        None,
        false,
        Duration::from_secs(30),
    );
    assert_eq!(
        fs::read_to_string(base.join("attempt-claude-3")).unwrap(),
        "resumed\n"
    );
    let log = fs::read_to_string(base.join("stand-in.log")).unwrap();
    let lines: Vec<_> = log
        .lines()
        .filter(|line| line.starts_with("claude-3 "))
        .collect();
    assert!(lines.len() >= 2, "{log}");
    assert!(lines[0].contains("deny"), "{log}");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("claude-3 0 ") && !line.contains("deny")),
        "{log}"
    );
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
        shown.contains("background service stopped · /doctor"),
        "{shown}"
    );
}

#[test]
fn every_slash_command_names_a_real_subcommand() {
    let temp = support::scratch_dir("slash-argv");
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
#[test]
#[ignore = "leads a terminal session for the tests here"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("no {role} stand-in here"));
}

#[cfg(unix)]
mod story {
    mod gate {
        include!("tui_matrix/gate.rs");
    }

    use std::path::{Path, PathBuf};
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
        processed: usize,
        parser: vt100::Parser,
    }

    impl Tui {
        fn open(command: &Command) -> Self {
            Self::at_width(command, 100)
        }

        fn at_width(command: &Command, cols: u16) -> Self {
            Self {
                session: Session::lead(command, 30, cols),
                processed: 0,
                parser: vt100::Parser::new(30, cols, 0),
            }
        }

        fn shown(&self) -> String {
            plain(&self.session.out)
        }

        fn wait(&mut self, time: Duration) {
            let deadline = Instant::now() + time;
            while Instant::now() < deadline {
                self.until("");
                assert!(self.session.pump(Duration::from_millis(100)), "exited");
            }
        }

        fn until(&mut self, needle: &str) {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                for i in self.processed..self.session.out.len() {
                    self.parser.process(&self.session.out[i..=i]);
                    if self.session.out[..=i].ends_with(b"\x1b[6n") {
                        let (y, x) = self.parser.screen().cursor_position();
                        self.session
                            .send(format!("\x1b[{};{}R", y + 1, x + 1).as_bytes());
                    }
                }
                self.processed = self.session.out.len();
                let shown = self.parser.screen().contents();
                if has(&shown, needle) {
                    return;
                }
                assert!(Instant::now() < deadline, "did not see {needle:?}\n{shown}");
                assert!(
                    self.session.pump(Duration::from_millis(100)),
                    "exited before {needle:?}\n{shown}"
                );
            }
        }

        fn answer(&mut self, command: &str, head: &str) -> (usize, String) {
            self.session.send(command.as_bytes());
            let deadline = Instant::now() + Duration::from_secs(20);
            let typed = format!("│ > {command} ");
            let mut submitted = false;
            loop {
                self.until("");
                let screen = self.parser.screen();
                let rows: Vec<_> = screen.rows(0, screen.size().1).collect();
                if self.session.out.ends_with(b"?25l") {
                    if !submitted && rows.iter().any(|row| row.starts_with(&typed)) {
                        self.session.send(b"\r");
                        submitted = true;
                    } else if submitted
                        && !rows.iter().any(|row| row.starts_with(&typed))
                        && let Some(answer) = answer_rows(&rows, command)
                    {
                        assert!(answer.1.contains(head), "{answer:?}");
                        return answer;
                    }
                }
                assert!(
                    Instant::now() < deadline,
                    "{head:?} never finished\n{}",
                    screen.contents()
                );
                assert!(self.session.pump(Duration::from_millis(100)), "exited");
            }
        }

        fn quit(mut self) -> String {
            self.session.send(b"\x03\x03");
            let deadline = Instant::now() + Duration::from_secs(5);
            while !self.session.exited() && Instant::now() < deadline {
                self.session.pump(Duration::from_millis(100));
            }
            self.shown()
        }
    }

    fn rendered_rows(frame: &str) -> Vec<String> {
        frame
            .split(";1H")
            .map(|row| {
                let text = row
                    .rsplit_once("\x1b[")
                    .filter(|(_, tail)| tail.bytes().all(|b| b.is_ascii_digit()))
                    .map_or(row, |(text, _)| text);
                plain(text.as_bytes())
            })
            .collect()
    }

    fn answer_rows(rows: &[String], command: &str) -> Option<(usize, String)> {
        let echo = format!("> {command}");
        let start = rows.iter().rposition(|row| row.trim_end() == echo)? + 1;
        let prompt = rows.iter().rposition(|row| row.starts_with('╭'))?;
        let answer = rows.get(start..prompt.checked_sub(1)?)?;
        let end = answer.iter().rposition(|row| !row.trim().is_empty())? + 1;
        let answer = &answer[..end];
        answer
            .first()?
            .starts_with('◆')
            .then(|| (answer.len(), answer.join("\n")))
    }

    #[test]
    fn an_answer_counts_every_row_after_its_command() {
        let rows = [
            "> /why Codex",
            "◆ Codex must reread src/",
            "aaaa",
            "aaaa.css:",
            "it changed since its last read.",
            "  ● Codex",
            "╭──────╮",
        ]
        .map(String::from);
        let (rows, _) = answer_rows(&rows, "/why Codex").expect("a finished answer");
        assert_eq!(rows, 4);
    }

    fn tui(home: &Path, dir: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, home)
            .current_dir(dir)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("NO_COLOR", "1")
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .arg("--home")
            .arg(home);
        command
    }

    struct Story {
        state: PathBuf,
        repo: PathBuf,
    }

    impl Story {
        fn run(&self, vendor: &str, event: &serde_json::Value) -> String {
            let output = support::hook_call(&self.state, vendor, "w1", &self.repo, &[], event);
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            let last = stderr.lines().last().unwrap_or_default();
            let diagnostic: serde_json::Value = serde_json::from_str(last)
                .unwrap_or_else(|_| panic!("{vendor} hook said\n{stderr}"));
            diagnostic["coverage"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        }

        fn claude(&self, phase: &str, tool: &str, call: &str) -> String {
            self.claude_file(phase, tool, call, "src/theme.css")
        }

        fn claude_file(&self, phase: &str, tool: &str, call: &str, path: &str) -> String {
            let file = self.repo.join(path);
            self.run(
                "claude-code",
                &serde_json::json!({
                    "session_id": "f1e66ebf-1c2d-4e5f-8a9b-0c1d2e3f4a5b",
                    "cwd": self.repo, "hook_event_name": phase,
                    "tool_name": tool, "tool_use_id": call,
                    "tool_input": {"file_path": file, "content": "body { color: blue }\n"},
                }),
            )
        }

        fn codex(&self, phase: &str, call: &str) -> String {
            let mut event = serde_json::json!({
                "session_id": "b2c3d4e5-6f70-4182-93a4-b5c6d7e8f901", "turn_id": "turn",
                "cwd": self.repo, "hook_event_name": phase,
                "tool_name": "apply_patch", "tool_use_id": call,
                "tool_input": {"command": "*** Begin Patch\n*** Update File: src/theme.css\n@@\n-body {}\n+body { color: red }\n*** End Patch"},
            });
            if phase == "PostToolUse" {
                event["tool_response"] =
                    serde_json::json!("Success. Updated the following files:\nM src/theme.css\n");
            }
            self.run("codex", &event)
        }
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

    #[test]
    fn a_two_agent_same_file_story_reads_as_people_would_say_it() {
        let base = support::socket_fits(support::scratch_dir("tui-feed-story"));
        let home = base.join("home");
        let repo = home.join("repo");
        fs_setup(&home, &repo);
        let repo = std::fs::canonicalize(&repo).unwrap();
        let state = home.join(".local/state/langspan");
        let mut daemon = daemon(&home, &state);
        let story = Story {
            state: state.clone(),
            repo: repo.clone(),
        };
        story.claude("UserPromptSubmit", "", "a-0");
        let mut tui_session = Tui::open(&tui(&home, &repo));
        tui_session.until(READY);
        assert_eq!(story.codex("PreToolUse", "bob-1"), "admitted");
        tui_session.until("Codex working on src/theme.css");
        assert_eq!(story.claude("PreToolUse", "Write", "a-1"), "denied");
        tui_session.until("Claude Code is waiting: Codex is editing src/theme.css");
        let why = "/why Claude Code";
        let mut answers =
            vec![tui_session.answer(why, "is waiting: Codex is editing src/theme.css.")];
        std::fs::write(repo.join("src/theme.css"), "body { color: red }\n").unwrap();
        assert_eq!(story.codex("PostToolUse", "bob-1"), "observed");
        tui_session.wait(Duration::from_secs(4));
        answers.push(tui_session.answer(why, "Claude Code isn't waiting."));
        assert!(!has(&answers[1].1, "is editing"), "{}", answers[1].1);
        assert_eq!(story.claude("PreToolUse", "Write", "a-2"), "denied_stale");
        tui_session.until("Claude Code must reread src/theme.css");
        let mut newcomer = Tui::open(&tui(&home, &repo));
        newcomer.until(READY);
        answers.push(newcomer.answer(why, "it changed since its last read."));
        newcomer.quit();
        assert_eq!(story.claude("PostToolUse", "Read", "a-3"), "read_recorded");
        assert_eq!(story.claude("PreToolUse", "Write", "a-4"), "admitted");
        tui_session.until("Claude Code resumed");
        answers.push(tui_session.answer(why, "Claude Code isn't waiting."));
        assert_eq!(story.run("codex", &serde_json::json!({
            "session_id": "b2c3d4e5-6f70-4182-93a4-b5c6d7e8f901", "turn_id": "turn",
            "cwd": repo, "hook_event_name": "PreToolUse", "tool_name": "apply_patch",
            "tool_use_id": "two-paths", "tool_input": {"command":
            "*** Begin Patch\n*** Update File: src/theme.css\n@@\n-body {}\n+body { color: red }\n*** Add File: src/unused.css\n+body {}\n*** End Patch"}
        })), "denied");
        tui_session.until("Codex is waiting: Claude Code is editing src/theme.css");
        answers.push(tui_session.answer("/why Codex", "Claude Code is editing src/theme.css."));
        assert!(!answers.last().unwrap().1.contains("unused.css"));
        let shown = tui_session.quit();
        daemon.stop();

        for raw in RAW {
            assert!(!has(&shown, raw), "raw event {raw:?} in the feed\n{shown}");
        }
        assert_eq!(hex_run(&shown), None, "a hex id without a name\n{shown}");
        for (rows, answer) in answers {
            assert!((1..=3).contains(&rows), "{rows} rows: {answer}");
            assert_eq!(hex_run(&answer), None, "{answer}");
        }
        assert!(!has(&shown, "coordination data"), "{shown}");
        assert!(!has(&shown, "langspan brief"), "{shown}");
        assert!(!has(&shown, "src/theme.css, src/theme.css"), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_fresh_terminal_shows_a_long_stale_refusal_in_three_rows() {
        let base = support::socket_fits(support::scratch_dir("why-long"));
        let home = base.join("home");
        let repo = home.join("repo");
        fs_setup(&home, &repo);
        let state = home.join(".local/state/langspan");
        let mut daemon = daemon(&home, &state);
        let story = Story {
            state,
            repo: repo.canonicalize().unwrap(),
        };
        let path = format!("src/{}.css", "a".repeat(200));
        std::fs::write(repo.join(&path), "old").unwrap();
        assert_eq!(
            story.claude_file("PostToolUse", "Read", "read", &path),
            "read_recorded"
        );
        std::fs::write(repo.join(&path), "new").unwrap();
        assert_eq!(
            story.claude_file("PreToolUse", "Write", "write", &path),
            "denied_stale"
        );
        let mut terminal = Tui::at_width(&tui(&home, &repo), 60);
        terminal.until(READY);
        let (rows, answer) = terminal.answer("/why Claude Code", "must reread");
        assert!((1..=3).contains(&rows), "{rows} rows: {answer}");
        assert!(answer.contains('…') && answer.contains(".css"), "{answer}");
        terminal.quit();
        daemon.stop();
    }

    #[test]
    fn ignored_edits_and_a_landing_hold_do_not_become_file_waits() {
        use langspan_core::{Command as RequestCommand, Outcome, RefusalKind, Request};
        let base = support::socket_fits(support::scratch_dir("why-holds"));
        let home = base.join("home");
        let repo = home.join("repo");
        fs_setup(&home, &repo);
        std::fs::write(repo.join(".gitignore"), "src/theme.css\n").unwrap();
        let state = home.join(".local/state/langspan");
        let mut daemon = daemon(&home, &state);
        let story = Story {
            state: state.clone(),
            repo: repo.canonicalize().unwrap(),
        };
        story.claude("UserPromptSubmit", "", "start");
        let mut terminal = Tui::open(&tui(&home, &repo));
        terminal.until(READY);
        let request = |id, command| {
            let response = langspan::ipc::client::call(&state, &Request::new(id, command)).unwrap();
            assert!(
                !matches!(response.outcome, Outcome::Error { .. }),
                "{response:?}"
            );
        };
        let sid = "f1e66ebf".to_owned();
        request(
            "dotless",
            RequestCommand::SessionRegister {
                session_id: sid,
                workspace_id: "w1".into(),
                parent: None,
                headless: false,
            },
        );
        assert_eq!(story.codex("PreToolUse", "ignored"), "admitted");
        assert_eq!(
            story.claude("PreToolUse", "Write", "ignored-conflict"),
            "denied"
        );
        let queue = state.join("land-queue");
        std::fs::create_dir_all(&queue).unwrap();
        let entry = queue.join("waiting.json");
        std::fs::write(&entry, serde_json::to_vec(&serde_json::json!({
            "submitted_workspace": "w1", "session": "claude-code.f1e66ebf-1c2d-4e5f-8a9b-0c1d2e3f4a5b",
            "commits": ["a"], "queued_ms": 1
        })).unwrap()).unwrap();
        request(
            "landing",
            RequestCommand::RecordRefusal {
                session_id: "claude-code.f1e66ebf-1c2d-4e5f-8a9b-0c1d2e3f4a5b".into(),
                kind: RefusalKind::LandingHeld,
                paths: vec!["src/other.css".into()],
                peer_session_id: None,
                renamed: vec![],
            },
        );
        terminal.until("landing is held: the integration branch is red");
        assert_eq!(story.codex("PostToolUse", "ignored"), "observed");
        assert_eq!(
            story.claude_file("PreToolUse", "Write", "visible", "src/other.css"),
            "admitted"
        );
        terminal.until("Claude Code working on src/other.css");
        let (rows, _) = terminal.answer(
            "/why Claude Code",
            "landing is waiting for the integration checks to pass.",
        );
        assert!((1..=3).contains(&rows));
        let waiting = || {
            let command = RequestCommand::StateSummary {
                root: Some(story.repo.to_string_lossy().into_owned()),
                from_ms: 0,
            };
            let response =
                langspan::ipc::client::call(&state, &Request::new("read", command)).unwrap();
            let Outcome::StateSummary { summary, .. } = response.outcome else {
                panic!("expected a state summary");
            };
            summary.waiting
        };
        assert_eq!(waiting(), 1);
        std::fs::remove_file(entry).unwrap();
        assert_eq!(waiting(), 0);
        let mut reopened = Tui::open(&tui(&home, &repo));
        reopened.until(READY);
        reopened.answer("/why Claude Code", "Claude Code isn't waiting.");
        reopened.quit();
        let shown = terminal.quit();
        assert!(
            has(&shown, "agent joined") || has(&shown, "agents joined"),
            "{shown}"
        );
        assert!(!shown.contains("f1e66ebf"), "{shown}");
        assert!(!shown.contains("◆ Codex working on"), "{shown}");
        assert!(!shown.contains("◆ Claude Code is waiting"), "{shown}");
        assert!(!shown.contains("resumed on src/other.css"), "{shown}");
        daemon.stop();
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
                .args(["init", "--quiet", "-b", "main"])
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
        let bin = home.join("bin");
        support::fake_services(&bin);
        let mut command = tui(&home, &base);
        command.env("PATH", support::launch_path(&bin));
        let mut tui_session = Tui::open(&command);
        tui_session.until("Say what you want built");
        tui_session.session.send(b"test goal\r");
        tui_session.until("Start a swarm on");
        tui_session.session.send(b"\r");
        tui_session.until("Connected Grok Build");
        let line = "Run your agents in one checkout: LangSpan refuses their overlapping edits.";
        tui_session.until(line);
        let raw = String::from_utf8_lossy(&tui_session.session.out);
        assert!(
            rendered_rows(&raw)
                .iter()
                .any(|row| row.trim_end().ends_with(line)),
            "{raw:?}"
        );
        let shown = tui_session.quit();
        let home = home.to_string_lossy().into_owned();
        assert!(!has(&shown, &home), "{shown}");
        assert!(has(&shown, "~/.grok/"), "{shown}");
        assert!(!has(&shown, "A worktree per agent works too"), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
