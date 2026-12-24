use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionStart {
    BeforePaneRecord,
    AfterPaneRecord,
}

#[test]
fn session_start_before_pane_record_joins_and_receives_brief() {
    assert_first_start(SessionStart::BeforePaneRecord);
}

#[test]
fn session_start_after_pane_record_joins_and_receives_brief() {
    assert_first_start(SessionStart::AfterPaneRecord);
}

fn assert_first_start(order: SessionStart) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let base = f.base.display();
    let host_id = "56ad237a-649e-4991-b777-77d1931b038a";
    let session_id = format!("claude-code.{host_id}");
    let real_tmux = f.base.join("tools/tmux");
    let real_tmux = real_tmux.display();
    let await_pane = match order {
        SessionStart::BeforePaneRecord => {
            let wrapper = f.tmux_stub_path();
            support::write_executable(
                &wrapper,
                format!(
                    r#"#!/bin/sh
if [ "$3" = split-window ]; then
  exec "{real_tmux}" "$@" ';' wait-for host-ready
fi
if [ "$1" = show-options ] && [ "$5" = @langspan-start ]; then
  "{real_tmux}" wait-for -S host-ready
  "{real_tmux}" wait-for allow-wait
fi
exec "{real_tmux}" "$@"
"#
                ),
            );
            ""
        }
        SessionStart::AfterPaneRecord => "tmux wait-for pane-recorded",
    };
    support::write_executable(
        f.base.join("bin/claude"),
        format!(
            r#"#!/bin/sh
[ "$1" = --version ] && {{ echo '2.1.337 (Claude Code)'; exit; }}
[ "$1" = auth ] && exit
{await_pane}
sed 's/@SESSION@/{host_id}/' "{base}/session-start.json" | LANGSPAN_TEST_HOST_PID= LANGSPAN_AUTOSTART=off LANGSPAN_TEST_HOOK_BUDGET_MS={FAKE_HOST_HOOK_BUDGET_MS} sh -c "$(cat "{base}/session-start.cmd")" > "{base}/reply" 2> "{base}/hook-stderr"
"{real_tmux}" wait-for -S hook-finished
"{real_tmux}" wait-for -S host-ready
read -r line
"#
        ),
    );

    let launch = f.start(&[], &f.env()).unwrap();
    let signal = match order {
        SessionStart::BeforePaneRecord => "allow-wait",
        SessionStart::AfterPaneRecord => "pane-recorded",
    };
    f.tmux_text(&["wait-for", "-S", signal, ";", "wait-for", "hook-finished"]);
    let Outcome::Events { events } = f.call(
        "order",
        Command::Events {
            after: 0,
            limit: 100,
        },
    ) else {
        panic!("expected coordinator events");
    };
    let registered = events.iter().position(|row| matches!(
        &row.event, langspan_core::Event::SessionRegistered { session } if session.session_id == session_id
    )).unwrap();
    let recorded = events.iter().position(|row| matches!(
        &row.event, langspan_core::Event::SwarmMemberStarted { swarm_id, .. } if swarm_id == &launch.swarm_id
    )).unwrap();
    assert!(recorded < registered, "{order:?}: host ran before Started");
    assert_eq!(
        events
            .iter()
            .filter(|row| matches!(&row.event,
        langspan_core::Event::SwarmMemberRebound { swarm_id, to, .. }
        if swarm_id == &launch.swarm_id && to == &session_id))
            .count(),
        1
    );

    let swarm = f.live().unwrap();
    let [member] = swarm.members.as_slice() else {
        panic!("expected one reserved member, got {:?}", swarm.members);
    };
    let reply: Value = serde_json::from_slice(&fs::read(f.base.join("reply")).unwrap()).unwrap();
    let context = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    let brief = format!(
        "LangSpan swarm {}. You are {} and you lead it.",
        launch.swarm_id, member.reservation.name
    );
    let joined =
        member.state == SwarmMemberState::Joined && member.reservation.session_id == session_id;
    let briefed =
        context.contains(&brief) && context.contains(&format!("(lead, you): {session_id}"));
    let stderr = fs::read_to_string(f.base.join("hook-stderr")).unwrap();
    assert!(
        joined && briefed,
        "{order:?}: state={:?}, joined={joined}, briefed={briefed}, hook stderr={stderr}",
        member.state
    );
}
