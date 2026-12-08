use super::*;

#[test]
fn ending_keeps_the_panes_and_records_exits_while_the_next_swarm_runs() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&["claude-code".into()], &f.env()).unwrap();
    super::add::joined(&f, 2);
    let panes = || {
        f.tmux_text(&[
            "list-panes",
            "-t",
            &run.window_id,
            "-F",
            "#{pane_id} #{pane_pid} #{pane_dead}",
        ])
    };
    let before = panes();
    let cli = |json: bool| {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut cmd, &f.home())
            .env("PATH", f.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .current_dir(f.root())
            .env("LANGSPAN_SWARM", &run.swarm_id)
            .arg("--state-dir")
            .arg(f.state())
            .args([
                "swarm",
                "end",
                "--session",
                &run.members[0].session_id,
                "--summary",
                "Review the parser",
                "--request-id",
                "finish",
            ]);
        if json {
            cmd.arg("--json");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(cli(false).contains("panes are open for review"));
    let replay: Value = serde_json::from_str(&cli(true)).unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(before, panes());
    let screen = || f.tmux_text(&["capture-pane", "-p", "-t", &run.control_pane]);
    support::wait_until("ended lanes and summary", Duration::from_secs(12), || {
        let text = screen();
        [
            "open for review",
            "Run ended: lead_ended",
            "Lead summary: Review the parser",
            "claude-1",
            "claude-2",
        ]
        .iter()
        .all(|s| text.contains(s))
    });
    attach_in_terminal(&f, &run, true);
    let second = f.start(&[], &f.env()).unwrap();
    assert_ne!(run.swarm_id, second.swarm_id);
    attach_in_terminal(&f, &run, false);
    f.tmux_text(&["kill-pane", "-t", &run.members[1].pane_id]);
    support::wait_until(
        "ended watcher records later exit",
        Duration::from_secs(12),
        || {
            matches!(f.call("review",Command::SwarmGet { workspace_id:f.workspace().into(), swarm_id:Some(run.swarm_id.clone()) }),
            Outcome::Swarm { swarm } if swarm.members[1].exit_reason == Some(langspan_core::SwarmExitReason::PaneClosed))
        },
    );
}

#[test]
fn owner_end_key_requires_confirmation_and_shows_the_pending_notice() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&["claude-code".into()], &f.env()).unwrap();
    super::add::joined(&f, 2);
    f.claim(&run.members[0]);
    let screen = || f.tmux_text(&["capture-pane", "-p", "-t", &run.control_pane]);
    let key = |k| f.tmux_text(&["send-keys", "-t", &run.control_pane, k]);
    f.tmux_text(&["kill-pane", "-t", &run.members[1].pane_id]);
    support::wait_until(
        "lead has one pending notice",
        Duration::from_secs(15),
        || screen().contains("1 notice waiting"),
    );
    key("E");
    support::wait_until("End asks for confirmation", Duration::from_secs(8), || {
        screen().contains("End run for review?")
    });
    key("n");
    assert!(f.live().unwrap().ended.is_none());
    key("E");
    key("y");
    support::wait_until("confirmed owner end", Duration::from_secs(12), || {
        screen().contains("Run ended: owner_ended")
    });
    assert!(f.pane_exists(&run.members[0].pane_id));
}
