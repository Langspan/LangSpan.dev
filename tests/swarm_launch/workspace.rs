use super::*;

#[test]
fn codex_project_member_joins_and_receives_its_brief() {
    if !require_tmux() {
        return;
    }
    let out = Process::new("python3")
        .args([
            "-I",
            "-B",
            "docs/evidence/swarm-host-codex/replay.py",
            env!("CARGO_BIN_EXE_langspan"),
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn conflicting_project_workspaces_refuse_before_start() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    let cli = || {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut cmd, &fixture.home())
            .current_dir(fixture.root())
            .env("PATH", fixture.path())
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("LANGSPAN_SWARM")
            .env("TMUX_TMPDIR", fixture.base.join("t"))
            .arg("--state-dir")
            .arg(fixture.state());
        cmd
    };
    for (host, id) in [("claude-code", "team-a"), ("codex", "team-b")] {
        let out = cli()
            .args([
                "hooks",
                "install",
                host,
                "--workspace",
                id,
                "--root",
                ".",
                "--apply",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let out = cli()
        .args(["swarm", "start", "--lead", "claude-code", "--json"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr).to_lowercase();
    assert!(!out.status.success(), "{out:?}");
    for expected in ["claude", "codex", "team-a", "team-b"] {
        assert!(error.contains(expected), "{error}");
    }
    assert!(!fixture.tmux(&["list-sessions"]).status.success());
}
