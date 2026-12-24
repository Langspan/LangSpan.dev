#[test]
fn setup_connects_after_a_yes_and_bare_langspan_says_so() {
    let base = Base::scratch();
    let home = base.join("home");
    let settings = home.join(".claude/settings.json");
    let setup = |answer: &str| {
        let binary = env!("CARGO_BIN_EXE_langspan");
        let mut command = inline_terminal(&home, &base, binary, "xterm-256color");
        command.env("LANGSPAN_AUTOSTART", "off");
        command.args(["setup", "--home"]).arg(&home);
        drive_inline(command, 32, &[("Set this up? [Y/n]", answer)])
    };
    let kept = setup("n\n");
    assert!(kept.contains("Nothing was changed."), "{kept}");
    assert!(!settings.exists(), "{kept}");
    let shown = setup("y\n");
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings).expect(&shown)).unwrap();
    for event in ["SessionStart", "PreToolUse"] {
        let hook = &written["hooks"][event][0]["hooks"][0]["command"];
        assert!(
            hook.as_str().is_some_and(|c| c.contains("langspan")),
            "{written}"
        );
    }
    fs::create_dir_all(home.join(".local/state")).unwrap();
    let _daemon = support::coordinator(&home.join(".local/state/langspan"));
    let bare = inline_run(&home, &base, &[], &[]);
    assert!(bare.contains("Connected: Claude Code"), "{bare}");
    assert!(!bare.contains("LangSpan is not set up yet."), "{bare}");
    for service in ["Library/LaunchAgents", ".config/systemd"] {
        assert!(!home.join(service).exists(), "{service}\n{shown}");
    }
    fs::remove_dir_all(base).unwrap();
}
