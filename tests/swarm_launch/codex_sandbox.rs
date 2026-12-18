use super::*;

#[test]
fn codex_member_uses_hooks_trusted_under_the_canonical_home() {
    use serde_json::json;

    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    let binary = env!("CARGO_BIN_EXE_langspan");
    let codex = f.home().join(".codex");
    fs::create_dir(&codex).unwrap();
    let cli = |home: &Path, args: &[&str]| {
        support::in_home(&mut Process::new(binary), home)
            .env_remove("CODEX_HOME")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", f.base.join("t"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("PATH", f.path())
            .current_dir(f.root())
            .arg("--state-dir")
            .arg(f.state())
            .args(args)
            .output()
            .unwrap()
    };
    let install = cli(&f.home(), &["install", "--hosts", "codex", "--apply"]);
    assert!(install.status.success(), "{install:?}");
    let settings: Value =
        serde_json::from_slice(&fs::read(codex.join("hooks.json")).unwrap()).unwrap();
    let mut rows = Vec::new();
    for (event, groups) in settings["hooks"].as_object().unwrap() {
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                rows.push(json!({"eventName": event, "enabled": true, "trustStatus": "trusted",
                    "handlerType": "command", "command": hook["command"], "matcher": group["matcher"]}));
            }
        }
    }
    let reply = |rows: Value| json!({"id":2,"result":{"data":[{"cwd":f.root(), "errors":[], "hooks":rows}]}});
    fs::write(codex.join("trusted"), reply(json!(rows)).to_string()).unwrap();
    fs::write(f.root().join("empty"), reply(json!([])).to_string()).unwrap();
    support::write_executable(
        f.base.join("bin/codex"),
        r#"#!/bin/sh
dir=${CODEX_HOME:-$HOME/.codex}
case "$*" in
  --version) echo 'codex-cli 0.174.0' ;;
  *app-server*)
    read -r line
    echo '{"id":1,"result":{}}'
    read -r line
    if [ "$dir" = "$(cat trusted-home)" ]; then cat "$dir/trusted"; else cat empty; fi
    echo ;;
  *) printf '%s' "$dir" > member-home; read -r line ;;
esac
"#,
    );
    let trusted = codex.canonicalize().unwrap();
    fs::write(
        f.root().join("trusted-home"),
        trusted.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    let args = ["swarm", "start", "--lead", "codex", "--json"];
    let other = f.base.join("other");
    fs::create_dir_all(other.join(".codex")).unwrap();
    let refused = cli(&other, &args);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("Codex hooks do not cover"),
        "{refused:?}"
    );
    let alias = f.base.join("alias");
    std::os::unix::fs::symlink(f.home(), &alias).unwrap();
    let launch = cli(&alias, &args);
    assert!(launch.status.success(), "{launch:?}");
    support::wait_until(
        "member uses its verified hook home",
        Duration::from_secs(8),
        || {
            fs::read(f.root().join("member-home"))
                .is_ok_and(|path| path == trusted.as_os_str().as_encoded_bytes())
        },
    );
}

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
                .is_some_and(|command| command[0] == serde_json::json!(["--no-daemon"]))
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
