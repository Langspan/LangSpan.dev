use super::{Base, Process, fs, support, text};

// A canonical terminal lets the test send an actual end-of-input (Ctrl-D)
// after a complete line. Keep stdout on the terminal too, as in a user session.
fn guide(base: &Base, answers: &str, explicit_home: bool) -> String {
    let mut command = Process::new("python3");
    support::in_home(&mut command, &base.home());
    command
        .current_dir(&base.0)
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
fn an_empty_home_can_choose_antigravity_or_leave() {
    let base = Base::new();
    fs::remove_dir_all(base.home().join(".claude")).unwrap();
    fs::remove_file(base.home().join(".claude.json")).unwrap();
    let before = base.snapshot();
    let shown = guide(&base, "1\nantigravity\nn\n", false);
    assert!(shown.contains("Try the demo first"), "{shown}");
    assert!(shown.contains("No coding agent detected"), "{shown}");
    assert!(shown.contains("antigravity (select explicitly)"), "{shown}");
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
