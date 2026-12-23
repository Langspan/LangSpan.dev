use super::*;

pub(super) fn start_with_paused_control(f: &Fixture) -> Launched {
    let wrapper = f.base.join("gated-langspan");
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = swarm ] && [ "$2" = view ]; then
    {tmux} wait-for allow-control || exit 1
fi
exec {} "$@"
"#,
        langspan::install::quote(env!("CARGO_BIN_EXE_langspan")),
        tmux = langspan::install::quote(f.base.join("tools/tmux").to_str().unwrap()),
    );
    support::write_executable(&wrapper, script);
    swarm::start_with(
        &StartRequest {
            state_dir: &f.state(),
            workspace_id: &f.workspace(),
            root: &f.root(),
            exe: &wrapper,
            lead: "claude-code",
            with: &[],
            size: (200, 50),
        },
        &f.env(),
    )
    .unwrap()
}

#[test]
fn a_paused_control_pane_leaves_a_request_to_expire_after_thirty_seconds() {
    if !require_tmux() {
        return;
    }
    let mut f = Fixture::unstarted("state");
    let ahead = f.base.join("clock-ahead");
    f.start_daemon_in(
        Path::new(env!("CARGO_BIN_EXE_langspan")),
        &[("LANGSPAN_TEST_CLOCK_AHEAD", &ahead)],
    );
    f.install_hooks();
    let run = start_with_paused_control(&f);
    joined(&f, 1);
    let lead = &run.members[0];
    let request = |id| {
        add(
            &f,
            &run.swarm_id,
            &lead.session_id,
            &lead.pane_id,
            id,
            false,
        )
    };
    let out = request("leave-unopened");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        f.live().unwrap().members[1].state,
        SwarmMemberState::Requested
    );
    fs::write(&ahead, "30000").unwrap();
    support::wait_until(
        "the unopened request expires",
        Duration::from_secs(15),
        || {
            f.live().is_some_and(|s| {
                s.members[1].state == SwarmMemberState::Unstarted && s.members[1].pane.is_none()
            })
        },
    );
    let notice = include_str!("../golden/briefing/swarm-lead-notices.txt")
        .trim_end()
        .split_once("\n\n")
        .unwrap()
        .1;
    let first = super::watcher::prompt(&f, &run, "unopened");
    assert!(first.contains(notice), "{first}");
    assert!(!super::watcher::prompt(&f, &run, "after-unopened").contains(notice));
    f.tmux_text(&["wait-for", "-S", "allow-control"]);
    let out = request("after-expiry");
    assert!(out.status.success(), "{out:?}");
    support::wait_until(
        "the control pane opens only the fresh request",
        Duration::from_secs(15),
        || {
            f.live().is_some_and(|s| {
                s.members.len() == 3
                    && s.members[2].state == SwarmMemberState::Joined
                    && s.members[1].state == SwarmMemberState::Unstarted
            })
        },
    );
    let panes = f.tmux_text(&["list-panes", "-t", &run.window_id, "-F", "#{pane_id}"]);
    assert_eq!(panes.lines().count(), 3, "{panes}");
}

fn add(
    f: &Fixture,
    swarm: &str,
    session: &str,
    pane: &str,
    request_id: &str,
    json: bool,
) -> std::process::Output {
    let server = f.tmux_text(&[
        "display-message",
        "-p",
        "-t",
        pane,
        "#{socket_path},#{pid},0",
    ]);
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    if json {
        cli.arg("--json");
    }
    support::in_home(&mut cli, &f.home())
        .current_dir(f.root())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TMUX_TMPDIR", f.base.join("t"))
        .env("TMUX", server.trim())
        .env("TMUX_PANE", pane)
        .env("LANGSPAN_SWARM", swarm)
        .arg("--state-dir")
        .arg(f.state())
        .args([
            "swarm",
            "add",
            "--session",
            session,
            "--host",
            "claude-code",
            "--request-id",
            request_id,
        ])
        .output()
        .unwrap()
}

pub(super) fn joined(f: &Fixture, count: usize) -> Swarm {
    support::wait_for(
        "all members join through SessionStart",
        Duration::from_secs(15),
        || {
            let swarm = f.live().ok_or("swarm absent from dashboard")?;
            if swarm.members.len() == count
                && swarm
                    .members
                    .iter()
                    .all(|m| m.state == SwarmMemberState::Joined)
            {
                Ok(swarm)
            } else {
                Err(format!("{:?}", swarm.members))
            }
        },
    )
}

#[test]
fn lead_adds_three_joined_members_in_tagged_panes_and_the_fourth_add_is_refused() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&[], &f.env()).unwrap();
    let lead = &run.members[0];
    joined(&f, 1);
    for count in 2..=4 {
        let id = format!("lead-add-{count}");
        let out = add(
            &f,
            &run.swarm_id,
            &lead.session_id,
            &lead.pane_id,
            &id,
            false,
        );
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            format!("Requested claude-{count} in swarm {}.", run.swarm_id)
        );
        let swarm = joined(&f, count);
        let listed = f.tmux_text(&[
            "list-panes",
            "-t",
            &run.window_id,
            "-F",
            "#{pane_id} #{window_id} #{@langspan-swarm} #{pane_dead}",
        ]);
        assert_eq!(listed.lines().count(), count + 1, "{listed}");
        let rows = f.tmux_text(&[
            "list-panes",
            "-t",
            &run.window_id,
            "-F",
            "#{pane_id} #{pane_top}",
        ]);
        let mut agent_rows = rows.lines().filter_map(|line| {
            let (pane, row) = line.split_once(' ').unwrap();
            (pane != run.control_pane).then(|| row.parse::<u32>().unwrap())
        });
        let first = agent_rows.next().unwrap();
        assert!(first > 1 && agent_rows.all(|row| row == first), "{rows}");
        for member in &swarm.members {
            let pane = &member.pane.as_ref().unwrap().pane_id;
            let expected = format!("{pane} {} {} 0", run.window_id, run.swarm_id);
            assert!(
                listed.lines().any(|line| line == expected),
                "{expected} missing from {listed}"
            );
        }
        if count == 2 {
            let replay = add(
                &f,
                &run.swarm_id,
                &lead.session_id,
                &lead.pane_id,
                &id,
                true,
            );
            assert!(replay.status.success(), "{replay:?}");
            let reply: Value = serde_json::from_slice(&replay.stdout).unwrap();
            assert_eq!(reply["replayed"], true);
            assert_eq!(
                reply["outcome"]["swarm"]["members"][1]["state"],
                "requested"
            );
            let worker = swarm.members.iter().find(|m| !m.reservation.lead).unwrap();
            let out = add(
                &f,
                &run.swarm_id,
                &worker.reservation.session_id,
                &worker.pane.as_ref().unwrap().pane_id,
                "member-add",
                false,
            );
            assert!(
                !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("lead"),
                "{out:?}"
            );
            assert_eq!(f.live().unwrap().members, swarm.members);
        }
    }
    let out = add(
        &f,
        &run.swarm_id,
        &lead.session_id,
        &lead.pane_id,
        "refused-add",
        false,
    );
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && (message.contains('4') || message.contains("four")),
        "{out:?}"
    );
    assert_eq!(f.live().unwrap().members.len(), 4);
}

#[test]
fn closed_control_pane_refuses_add_before_reserving_a_member() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&[], &f.env()).unwrap();
    let lead = &run.members[0];
    let before = joined(&f, 1);
    f.tmux_text(&["kill-pane", "-t", &run.control_pane]);
    let out = add(
        &f,
        &run.swarm_id,
        &lead.session_id,
        &lead.pane_id,
        "refused-add",
        false,
    );
    assert!(
        !out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains("control pane is closed"),
        "{out:?}"
    );
    assert_eq!(f.live().unwrap().members, before.members);
}

#[test]
fn control_reports_unstarted_when_tmux_cannot_split_the_window() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let wrapper = f.tmux_stub_path();
    let flag = f.base.join("refuse-split");
    support::write_executable(
        &wrapper,
        format!(
            r#"#!/bin/sh
for arg do
  if [ "$arg" = split-window ] && [ -f "{}" ]; then
    echo 'injected split-window failure' >&2
    exit 1
  fi
done
exec "{}" "$@"
"#,
            flag.display(),
            f.base.join("tools/tmux").display()
        ),
    );
    let run = f.start(&[], &f.env()).unwrap();
    joined(&f, 1);
    fs::write(flag, []).unwrap();
    let lead = &run.members[0];
    let out = add(
        &f,
        &run.swarm_id,
        &lead.session_id,
        &lead.pane_id,
        "split-fails",
        false,
    );
    assert!(out.status.success(), "{out:?}");
    support::wait_until(
        "the control pane reports the failed split",
        Duration::from_secs(10),
        || {
            f.live().is_some_and(|s| {
                s.members.len() == 2
                    && s.members.iter().any(|m| {
                        !m.reservation.lead
                            && m.state == SwarmMemberState::Unstarted
                            && m.pane.is_none()
                    })
            })
        },
    );
    let listed = f.tmux_text(&["list-panes", "-t", &run.window_id, "-F", "#{pane_id}"]);
    assert_eq!(listed.lines().count(), 2, "{listed}");
}
