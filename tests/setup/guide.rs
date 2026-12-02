use super::{Base, Process, fs, support, text};

// A canonical terminal lets the test send an actual end-of-input (Ctrl-D)
// after a complete line. Keep stdout on the terminal too, as in a user session.
fn guide(base: &Base, answers: &str, explicit_home: bool) -> String {
    let mut command = Process::new("python3");
    support::in_home(&mut command, &base.home());
    command
        .current_dir(&base.0)
        .env("TERM", "xterm-256color")
        .env("NO_COLOR", "1")
        .args(["-I", "-B", "-c", include_str!("terminal.py")])
        .arg(answers)
        .arg(env!("CARGO_BIN_EXE_langspan"));
    if explicit_home {
        command.arg("--home").arg(base.home());
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    text(&output)
}

#[test]
fn selecting_codex_previews_only_codex_and_cancel_or_eof_writes_nothing() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let before = base.snapshot();
    for answer in ["n\n", "\u{4}"] {
        let shown = guide(&base, &format!("1\ncodex\n{answer}"), false);
        assert!(shown.contains("Connect my coding agents"), "{shown}");
        assert!(shown.contains("Try the demo first"), "{shown}");
        let (_, preview) = shown.split_once("Review changes").expect(&shown);
        let (changes, _) = preview.split_once("[Y/n]").expect(&shown);
        assert!(changes.contains("~/.codex/config.toml"), "{shown}");
        assert!(!shown.contains('\x1b'), "{shown}");
        assert!(shown.contains(".codex/config.toml"), "{shown}");
        assert!(shown.contains(".codex/hooks.json"), "{shown}");
        assert!(!shown.contains(".claude/settings.json"), "{shown}");
        assert_eq!(base.snapshot(), before);
    }
}

#[test]
fn selecting_codex_writes_its_files_and_a_returning_user_can_add_claude() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let claude = base.home().join(".claude/settings.json");
    let codex = base.home().join(".codex/config.toml");
    let shown = guide(&base, "1\ncodex\ny\n", true);
    let config = fs::read_to_string(&codex).expect(&shown);
    assert!(config.contains("langspan"), "{shown}");
    let (_, result) = shown.split_once("Codex connection").expect(&shown);
    for field in ["Settings", "Startup hook", "MCP briefing"] {
        assert!(result.contains(field), "{shown}");
    }
    assert!(!shown.contains("Source index languages"), "{shown}");
    assert!(!claude.exists(), "{shown}");
    let shown = guide(&base, "1\nclaude-code\ny\n", true);
    assert!(
        fs::read_to_string(claude)
            .expect(&shown)
            .contains("langspan")
    );
    assert_eq!(fs::read_to_string(codex).unwrap(), config);
}

#[test]
fn a_typo_retries_the_whole_selection_before_previewing_any_files() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let before = base.snapshot();
    let shown = guide(&base, "1\nClaude Code,cdoex\n2\nn\n", true);
    let (_, retry) = shown.split_once("Unknown agent").expect(&shown);
    let (_, preview) = retry.split_once("Review changes").expect(&shown);
    assert!(preview.contains(".codex/config.toml"), "{shown}");
    assert!(!preview.contains(".claude/settings.json"), "{shown}");
    assert_eq!(base.snapshot(), before);
}

#[test]
fn claude_without_mcp_settings_shows_how_to_finish_setup() {
    let base = Base::new();
    fs::remove_file(base.home().join(".claude.json")).unwrap();
    fs::remove_file(base.home().join(".claude/.claude.json")).unwrap();
    let shown = guide(&base, "1\nClaude Code\ny\n", true);
    let (_, result) = shown.split_once("Claude Code connection").expect(&shown);
    for message in ["Hooks saved", "Needs setup", "Start Claude Code once"] {
        assert!(result.contains(message), "{shown}");
    }
    assert!(base.home().join(".claude/settings.json").is_file());
    assert!(!base.home().join(".claude.json").exists());
}

#[test]
fn an_empty_home_can_choose_antigravity_or_leave() {
    let base = Base::new();
    fs::remove_dir_all(base.home().join(".claude")).unwrap();
    fs::remove_file(base.home().join(".claude.json")).unwrap();
    let before = base.snapshot();
    let shown = guide(&base, "1\nantigravity\nn\n", false);
    assert!(shown.contains("Try the demo first"), "{shown}");
    assert!(shown.contains("No coding agent detected"), "{shown}");
    assert!(
        shown
            .lines()
            .any(|line| line.contains("Antigravity") && line.contains("explicitly")),
        "{shown}"
    );
    assert!(
        shown.contains(".gemini") || shown.contains(".agents") || shown.contains(".antigravity"),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before);
}

#[test]
fn the_guide_leaves_claude_plugin_hooks_in_place() {
    let base = Base::new();
    fs::write(
        base.home().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let before = base.snapshot();
    let shown = guide(&base, "1\nclaude-code,codex\nn\n", true);
    assert!(
        shown.contains("already enables the LangSpan plugin"),
        "{shown}"
    );
    assert!(shown.contains(".codex/config.toml"), "{shown}");
    assert!(!shown.contains(".claude/settings.json"), "{shown}");
    assert_eq!(base.snapshot(), before);
}
