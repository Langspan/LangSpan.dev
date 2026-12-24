use super::*;

#[test]
fn installed_guide_skips_when_tmux_is_unavailable() {
    let mut command = Process::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "critical_flows::installed_guide_connects_first_agent_and_lands_its_commit",
            "--nocapture",
        ])
        .env("PATH", "/dev/null")
        .env_remove("LANGSPAN_REQUIRE_TOOLS");
    let out = support::run_step("guide without tmux", Duration::from_secs(5), command);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("skipped: tmux 3.2 or later"),
        "{out:?}"
    );
}

#[test]
fn installed_guide_connects_first_agent_and_lands_its_commit() {
    if !require_tmux() {
        return;
    }
    let mut f = Fixture::unstarted("home/.local/state/langspan");
    let binary = release_smoke::packaged::install_binary(
        &f.base,
        &support::langspan_executable(),
        Path::new(env!("CARGO_MANIFEST_DIR")),
    )
    .unwrap();
    std::os::unix::fs::symlink(&binary, f.base.join("bin/langspan")).unwrap();
    f.start_daemon_with(&binary);
    let work = f.root();
    let hub = f.base.join("hub.git");
    support::git(&f.base, &["init", "--bare", "-b", "main", "hub.git"]);
    support::git(&work, &["remote", "add", "origin", hub.to_str().unwrap()]);
    fs::create_dir(work.join(".langspan")).unwrap();
    fs::write(
        work.join(".langspan/land.json"),
        r#"{"version":1,"onto":"main","gate":["git","diff","--exit-code"]}"#,
    )
    .unwrap();
    support::git(&work, &["add", ".langspan"]);
    support::git(&work, &["commit", "-qm", "landing policy"]);
    support::git(&work, &["push", "-qu", "origin", "main"]);
    fs::create_dir(f.home().join(".claude")).unwrap();
    fs::write(f.home().join(".claude.json"), "{}").unwrap();
    let host = f.base.join("bin/claude");
    let id = "e71b63e0-3a9d-4dd8-bc1b-3bf1c99c00d0";
    let session = format!("claude-code.{id}");
    let event = f.event_template("session-start").replace("@SESSION@", id);
    fs::write(f.base.join("first.json"), event).unwrap();
    support::write_executable(
        &host,
        r#"#!/bin/sh
set -eu
if [ "${1:-}" = --version ]; then echo '2.1.337 (Claude Code)'; exit; fi
sh -c "$(cat "$HOME/../start.cmd")" < "$HOME/../first.json"
langspan brief "$1" --request-id first-brief
printf 'first change\n' > first.txt
git add first.txt
git -c user.name=Agent -c user.email=agent@example.invalid commit -qm first
langspan land "$(git rev-parse HEAD)" --session "$1" --request-id first-land
"#,
    );
    let recorder = f.base.join("recorder");
    let sock = recorder.to_str().unwrap();
    let path = format!("PATH={}", f.path().to_str().unwrap());
    let home = format!("HOME={}", f.home().display());
    let tmux_dir = format!("TMUX_TMPDIR={}", f.base.join("t").display());
    let user_home = f.home();
    let environment = [
        "/usr/bin/env",
        "-i",
        &home,
        &path,
        &tmux_dir,
        "TERM=xterm-256color",
        "LANGSPAN_AUTOSTART=off",
        "langspan",
    ];
    let explicit_home = ["--home", user_home.to_str().unwrap()];
    let open = [
        "-S",
        sock,
        "new-session",
        "-d",
        "-x",
        "120",
        "-y",
        "40",
        "-c",
    ];
    let keep = [";", "set-option", "-g", "remain-on-exit", "on"];
    let root = [work.to_str().unwrap()];
    tui::client(
        &f,
        "open installed setup",
        &[
            &open[..],
            &root,
            &environment,
            &["setup"],
            &explicit_home,
            &keep,
        ]
        .concat(),
    );
    let screen = |needle: &str| {
        support::wait_for(needle, Duration::from_secs(20), || {
            let frame = tui::client(
                &f,
                "read setup",
                &["-S", sock, "capture-pane", "-p", "-S", "-100"],
            );
            frame.contains(needle).then_some(()).ok_or(frame)
        });
    };
    screen("Set this up? [Y/n]");
    assert!(!f.home().join(".claude/settings.json").exists());
    tui::client(&f, "connect", &["-S", sock, "send-keys", "y", "Enter"]);
    screen("Next, Claude Code: start a new session");
    let again = ["-S", sock, "respawn-pane", "-k", "-c"];
    tui::client(
        &f,
        "open installed status",
        &[&again[..], &root, &environment, &explicit_home].concat(),
    );
    screen("Connected: Claude Code");
    for service in ["Library/LaunchAgents", ".config/systemd"] {
        assert!(!f.home().join(service).exists(), "{service}");
    }
    let settings: Value =
        serde_json::from_slice(&fs::read(f.home().join(".claude/settings.json")).unwrap()).unwrap();
    let start = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    fs::write(f.base.join("start.cmd"), start).unwrap();
    fs::write(
        f.home().join(".gitconfig"),
        "[user]\n\tname = Critical Flow\n\temail = critical-flow@example.invalid\n",
    )
    .unwrap();
    let mut agent = Process::new(host);
    agent
        .env_clear()
        .env("HOME", f.home())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(&work)
        .arg(&session);
    let out = support::run_step("first session and land", Duration::from_secs(30), agent);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains(&session),
        "{out:?}"
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("LANDED"),
        "{out:?}"
    );
    assert_eq!(
        support::git(&hub, &["show", "main:first.txt"]),
        "first change\n"
    );
}
