use std::{fs, path::PathBuf, process::Command};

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
        "Hide",
        "Wait+Screen@60s /claude-3 resumed after the landing/",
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

fn demo_printed(file: &str) -> String {
    let demo = fs::read_to_string(recordings().join("demo.sh")).unwrap();
    let line = demo
        .lines()
        .find(|l| l.starts_with("printf '") && l.ends_with(&format!("' > {file}")))
        .unwrap_or_else(|| panic!("no printf to {file}\n{demo}"));
    line["printf '".len()..line.len() - format!("' > {file}").len()].replace("\\n", "\n")
}

fn gate_passes(work: &std::path::Path) -> bool {
    let land: serde_json::Value = serde_json::from_str(&demo_printed(".langspan/land.json")).unwrap();
    let gate: Vec<String> = serde_json::from_value(land["gate"].clone()).unwrap();
    Command::new(&gate[0])
        .args(&gate[1..])
        .current_dir(work)
        .status()
        .unwrap()
        .success()
}

#[cfg(unix)]
#[test]
fn the_recordings_gate_passes_only_once_the_theme_is_dark() {
    let work = scratch::scratch_dir("story-gate");
    fs::create_dir_all(work.join("src")).unwrap();
    fs::write(work.join("src/theme.css"), demo_printed("src/theme.css")).unwrap();
    assert!(!gate_passes(&work), "the gate passed the light theme");
}

#[cfg(unix)]
fn stand_in(name: &str, member: &str, hook: &str, theme: &str) -> (PathBuf, std::process::Child) {
    use std::os::unix::{fs::PermissionsExt, process::CommandExt};
    let path = std::env::var_os("PATH").unwrap_or_default();
    let base = scratch::scratch_dir(&format!("stand-in-{name}"));
    fs::create_dir_all(base.join("work/src")).unwrap();
    fs::create_dir_all(base.join(".claude")).unwrap();
    fs::create_dir_all(base.join("bin")).unwrap();
    fs::write(base.join("work/src/theme.css"), theme).unwrap();
    let entry = serde_json::json!([{"hooks": [{"type": "command", "command": hook}]}]);
    let settings = serde_json::json!({"hooks": {"PreToolUse": entry, "PostToolUse": entry}});
    fs::write(base.join(".claude/settings.json"), settings.to_string()).unwrap();
    let stub = base.join("bin/langspan");
    fs::write(&stub, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    let mut search = vec![base.join("bin")];
    search.extend(std::env::split_paths(&path));
    let child = Command::new("sh")
        .arg(recordings().join("stand-in.sh"))
        .args(["--session-id", name])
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
fn stand_in_log(base: &std::path::Path) -> String {
    fs::read_to_string(base.join("stand-in.log")).unwrap_or_default()
}

#[cfg(unix)]
fn finished(member: &str, base: &std::path::Path, mut child: std::process::Child) -> String {
    let done = format!("{member} done ");
    let outcome = waits::wait_for(
        &format!("{member} to finish its attempt"),
        std::time::Duration::from_secs(60),
        || {
            stand_in_log(base)
                .lines()
                .find_map(|l| l.strip_prefix(&done).map(str::to_owned))
                .ok_or_else(|| stand_in_log(base))
        },
    );
    Command::new("kill")
        .args(["-TERM", "--", &format!("-{}", child.id())])
        .status()
        .unwrap();
    child.wait().unwrap();
    outcome
}

#[cfg(unix)]
#[test]
fn a_stand_in_writer_that_is_not_admitted_leaves_the_theme_alone() {
    let light = ":root {\n  --bg: #ffffff;\n}\n";
    let runs: Vec<_> = [
        (
            "deny",
            r#"printf '{"hookSpecificOutput":{"permissionDecision":"deny"}}'"#,
        ),
        ("fail", "exit 1"),
    ]
    .into_iter()
    .map(|(name, hook)| (name, stand_in(name, "claude-2", hook, light)))
    .collect();
    for (name, (base, child)) in runs {
        assert_eq!(finished("claude-2", &base, child), "refused", "{name}");
        let theme = fs::read_to_string(base.join("work/src/theme.css")).unwrap();
        assert_eq!(theme, light, "{name}: the stand-in wrote without admission");
        let log = stand_in_log(&base);
        let asked = log.lines().find(|l| l.starts_with("claude-2 ")).unwrap();
        let ran = if name == "deny" {
            "claude-2 0 "
        } else {
            "claude-2 1 "
        };
        assert!(asked.starts_with(ran), "{name}: {asked}");
    }
}

#[cfg(unix)]
#[test]
fn an_admitted_stand_in_writes_the_dark_theme_the_gate_wants() {
    let (base, child) = stand_in("grant", "claude-2", "cat > /dev/null", &demo_printed("src/theme.css"));
    assert_eq!(finished("claude-2", &base, child), "wrote", "{}", stand_in_log(&base));
    assert!(gate_passes(&base.join("work")), "{}", fs::read_to_string(base.join("work/src/theme.css")).unwrap());
}

#[cfg(unix)]
#[test]
fn a_stand_in_writer_that_cannot_edit_reports_the_failure() {
    let (base, child) = stand_in("no-theme", "claude-2", "cat > /dev/null", ":root {\n  --fg: #1f2328;\n}\n");
    assert_eq!(finished("claude-2", &base, child), "edit failed", "{}", stand_in_log(&base));
}

#[cfg(unix)]
#[test]
fn a_refused_stand_in_resumes_once_the_file_is_free() {
    let hook = r#"cat > /dev/null; if [ -e "$HOME/asked" ]; then exit 0; fi; touch "$HOME/asked"; printf '{"hookSpecificOutput":{"permissionDecision":"deny"}}'"#;
    let (base, child) = stand_in("resume", "claude-3", hook, ":root {\n  --bg: #ffffff;\n}\n");
    assert_eq!(finished("claude-3", &base, child), "resumed", "{}", stand_in_log(&base));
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
