use std::{fs, path::PathBuf, process::Command};

#[path = "support/scratch.rs"]
mod scratch;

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
    let dark = light.replace("--bg: #ffffff;", "--bg: #0d1117;");
    assert!(passes(&dark), "{gate:?} failed the dark theme");
}

#[cfg(unix)]
#[test]
fn a_stand_in_writer_that_is_not_admitted_leaves_the_theme_alone() {
    use std::os::unix::{fs::PermissionsExt, process::CommandExt};
    let light = ":root {\n  --bg: #ffffff;\n}\n";
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut runs: Vec<_> = [
        (
            "deny",
            r#"printf '{"hookSpecificOutput":{"permissionDecision":"deny"}}'"#,
        ),
        ("fail", "exit 1"),
    ]
    .into_iter()
    .map(|(name, hook)| {
        let base = scratch::scratch_dir(&format!("stand-in-{name}"));
        fs::create_dir_all(base.join("work/src")).unwrap();
        fs::create_dir_all(base.join(".claude")).unwrap();
        fs::create_dir_all(base.join("bin")).unwrap();
        fs::write(base.join("work/src/theme.css"), light).unwrap();
        let settings = serde_json::json!({
            "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": hook}]}]}
        });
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
            .env("LANGSPAN_SWARM_MEMBER", "claude-2")
            .env("PATH", std::env::join_paths(search).unwrap())
            .process_group(0)
            .spawn()
            .unwrap();
        (name, base, child)
    })
    .collect();
    let started = std::time::Instant::now();
    let logged = |base: &PathBuf| {
        fs::read_to_string(base.join("stand-in.log"))
            .unwrap_or_default()
            .lines()
            .find(|l| l.starts_with("claude-2 "))
            .map(str::to_owned)
    };
    while runs.iter().any(|(_, base, _)| logged(base).is_none()) {
        assert!(started.elapsed().as_secs() < 30, "no stand-in asked");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    std::thread::sleep(std::time::Duration::from_millis(7500));
    for (_, _, child) in &mut runs {
        Command::new("kill")
            .args(["-TERM", "--", &format!("-{}", child.id())])
            .status()
            .unwrap();
        child.wait().unwrap();
    }
    for (name, base, _) in runs {
        let theme = fs::read_to_string(base.join("work/src/theme.css")).unwrap();
        assert_eq!(theme, light, "{name}: the stand-in wrote without admission");
        let asked = logged(&base).unwrap();
        let ran = if name == "deny" {
            "claude-2 0 "
        } else {
            "claude-2 1 "
        };
        assert!(asked.starts_with(ran), "{name}: {asked}");
    }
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
