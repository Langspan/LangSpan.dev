//! Stop records each member whose pane it closes as exited, whether or not
//! its host sends an end hook (#1354). The fake `claude` sends no SessionEnd
//! unless told `ends-on-term`, as agy 1.5.25 sends none.
use super::*;
use langspan_core::{Event, SwarmExitReason};

fn exits(f: &Fixture, swarm_id: &str) -> Vec<(String, Option<SwarmExitReason>)> {
    let events = match f.call(
        "events",
        Command::Events {
            after: 0,
            limit: 1000,
        },
    ) {
        Outcome::Events { events } => events,
        other => panic!("{other:?}"),
    };
    let mut exits = Vec::new();
    let mut stopped = false;
    for event in events.into_iter().map(|e| e.event) {
        match event {
            Event::SwarmMemberExited {
                swarm_id: id,
                member,
                reason,
                ..
            } if id == swarm_id => {
                assert!(!stopped, "{member} exited after the stop");
                exits.push((member, reason));
            }
            Event::SwarmStopped { swarm_id: id } if id == swarm_id => stopped = true,
            _ => {}
        }
    }
    assert!(stopped, "the swarm was never stopped");
    exits.sort_by(|a, b| a.0.cmp(&b.0));
    exits
}

#[test]
fn stop_records_the_exit_of_a_member_whose_host_sends_no_end_hook() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&["claude-code".into()], &f.env()).unwrap();
    super::add::joined(&f, 2);

    let stopped = swarm::stop_with(&f.state(), &f.workspace(), &f.env()).unwrap();

    assert!(stopped.left.is_empty(), "{stopped:?}");
    let closed = Some(SwarmExitReason::PaneClosed);
    assert_eq!(
        exits(&f, &run.swarm_id),
        [("claude-1".into(), closed), ("claude-2".into(), closed)]
    );
}

#[test]
fn a_session_end_racing_the_stop_records_one_exit() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&["claude-code".into()], &f.env()).unwrap();
    super::add::joined(&f, 2);
    let worker = &run.members[1];
    f.tmux_text(&["send-keys", "-t", &worker.pane_id, "ends-on-term", "Enter"]);
    support::wait_until(
        "the worker ends its session on TERM",
        Duration::from_secs(5),
        || f.base.join("ends-on-term").is_file(),
    );

    swarm::stop_with(&f.state(), &f.workspace(), &f.env()).unwrap();

    assert_eq!(
        exits(&f, &run.swarm_id),
        [
            ("claude-1".into(), Some(SwarmExitReason::PaneClosed)),
            ("claude-2".into(), Some(SwarmExitReason::SessionEnded)),
        ]
    );
}

#[test]
fn stop_records_no_exit_for_a_member_whose_pane_it_leaves() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&[], &f.env()).unwrap();
    super::add::joined(&f, 1);
    let tagged = &run.members[0];
    let request = f.call(
        "reserve-second",
        Command::SwarmAdd {
            swarm_id: run.swarm_id.clone(),
            by: tagged.session_id.clone().into(),
            host: "claude-code".into(),
            session_id: "claude-code.6f6c1d6e-2b1a-4c3e-8a5f-0d4b2e7c9a11".into(),
        },
    );
    assert!(matches!(request, Outcome::Swarm { .. }), "{request:?}");
    let untagged = f.tmux_text(&[
        "split-window",
        "-d",
        "-t",
        &tagged.pane_id,
        "-P",
        "-F",
        "#{pane_id} #{pane_pid}",
        "sleep 600",
    ]);
    let (untagged, pid) = untagged.trim().split_once(' ').unwrap();
    let observed = f.call(
        "forged-member",
        Command::ObserveSwarm {
            swarm_id: run.swarm_id.clone(),
            step: SwarmStep::Started {
                member: "claude-2".into(),
                pane_id: untagged.into(),
                pid: pid.parse().unwrap(),
            },
        },
    );
    assert!(matches!(observed, Outcome::Swarm { .. }), "{observed:?}");

    let stopped = swarm::stop_with(&f.state(), &f.workspace(), &f.env()).unwrap();

    assert_eq!(stopped.left, [untagged.to_owned()]);
    assert!(f.pane_exists(untagged));
    assert_eq!(
        exits(&f, &run.swarm_id),
        [("claude-1".into(), Some(SwarmExitReason::PaneClosed))]
    );
}
