use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[path = "support/scratch.rs"]
mod scratch;

#[path = "support/waits.rs"]
mod waits;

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
        "Wait+Screen@20s /Connect them\\?/",
        "Type \"1\"",
        "Wait+Screen@30s /Connected Claude Code/",
        "Type \"/swarm add dark mode\"",
        "Wait+Screen@60s /write refused/",
        "Up",
        "Right",
        "Enter",
        "Wait+Screen@20s /editing now: .?src.theme\\.css/",
        "Wait+Screen@60s /check recorded/",
        "Wait+Screen@60s /landed/",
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
    use std::os::unix::{fs::PermissionsExt, process::CommandExt};
    let base = scratch::scratch_dir(&format!("stand-in-{label}"));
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
    let executable = |path: &Path, text: &str| {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    executable(&base.join("bin/langspan"), "#!/bin/sh\nexit 1\n");
    if sed_fails {
        executable(&base.join("bin/sed"), "#!/bin/sh\nexit 1\n");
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
    waits::wait_until(&format!("{label} finished the edit"), limit, || {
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
    let work = scratch::scratch_dir("story-gate");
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
