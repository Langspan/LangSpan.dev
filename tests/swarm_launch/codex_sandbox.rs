use super::*;

#[test]
fn sandbox_notice_reaches_the_picker_and_allows_the_original_pane_command() {
    if !require_tmux() {
        return;
    }
    for (config, warning) in [
        (
            "sandbox_mode = \"workspace-write\"",
            "Codex workspace-write blocks LangSpan's socket.",
        ),
        (
            "invalid line",
            "LangSpan can't tell which Codex sandbox is active.",
        ),
    ] {
        let f = Fixture::new();
        f.install_hooks();
        let mut hooks = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let out = support::in_home(&mut hooks, &f.home())
            .env("PATH", f.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(f.state())
            .args(["hooks", "install", "codex", "--workspace"])
            .arg(f.workspace())
            .arg("--root")
            .arg(f.root())
            .arg("--apply")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        codex_host::install(&f.base.join("bin"));
        let codex = f.home().join(".codex");
        fs::create_dir_all(&codex).unwrap();
        fs::write(codex.join("config.toml"), config).unwrap();
        let launch = f.start(&["codex".into()], &f.env()).unwrap();
        assert_eq!(launch.notices.len(), 3);
        assert_eq!(launch.notices[0], "not verified with Codex 9.9.9");
        assert!(launch.notices[1].starts_with(warning));
        assert_eq!(launch.notices[2], super::lead::CLAUDE_LEAD);
        support::wait_until("Codex pane argv", Duration::from_secs(8), || {
            fs::read(f.root().join("pane-command"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|command| command[0] == serde_json::json!(["--no-daemon",
                    "Start the assignment from your swarm lead. If it has not arrived, run `langspan brief SESSION --wait` with your own session ID from the roster. Keep waiting through timeouts until the lead sends your part or the swarm ends."]))
        });
        swarm::save_choice(
            &f.state(),
            &swarm::Choice {
                lead: "codex".into(),
                with: vec![],
            },
        )
        .unwrap();
        let pane = f.tmux_text(&[
            "new-window",
            "-dP",
            "-F",
            "#{pane_id}",
            "-c",
            f.root().to_str().unwrap(),
            "-e",
            &format!("CODEX_HOME={}", codex.display()),
            "env",
            &format!("PATH={}", f.path().to_str().unwrap()),
            "LANGSPAN_AUTOSTART=off",
            "LANGSPAN_TEST_SWARM_CALL_MS=15000",
            env!("CARGO_BIN_EXE_langspan"),
            "--state-dir",
            f.state().to_str().unwrap(),
            "swarm",
            "view",
        ]);
        let pane = pane.trim();
        let screen = || f.tmux_text(&["capture-pane", "-pt", pane]);
        support::wait_until("swarm control pane", Duration::from_secs(8), || {
            screen().contains("Swarm control")
        });
        f.tmux_text(&["send-keys", "-t", pane, "n"]);
        support::wait_until(
            "sandbox warning in start screen",
            Duration::from_secs(8),
            || {
                let text = screen()
                    .lines()
                    .filter_map(|line| line.split('│').nth(1))
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join(" ");
                text.contains(warning)
                    && text.contains("not verified with Codex 9.9.9")
                    && text.contains(super::lead::CODEX_LEAD)
                    && text.contains("To allow it, set sandbox_mode = \"danger-full-access\" in Codex's config.toml (in the active profile if it sets one).")
            },
        );
    }
}
