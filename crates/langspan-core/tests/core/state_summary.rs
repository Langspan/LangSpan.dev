//! Which sessions count as working, waiting, idle and over.
use crate::records;
use langspan_core::{BRIEF_HORIZON_MS, Command, Event, State, ToolResult, apply, state_summary};
use proptest::prelude::*;
use serde_json::json;

const ALICE: &str = "claude-code.alice-1234567890";
const BOB: &str = "codex.bob-0987654321";
const SESSIONS: [(&str, &str); 2] = [(ALICE, "/repos/work"), (BOB, "/repos/other")];
const HALF_HOUR: u64 = 30 * 60_000;
const TWO_HOURS: u64 = 4 * HALF_HOUR;

proptest! {
    #[test]
    fn every_session_of_this_run_is_counted_once(cases in prop::collection::vec((0u8..6,any::<bool>()), 1..12)) {
        let mut data = serde_json::to_value(State::default()).unwrap();
        data["generation"] = json!(2);
        data["workspaces"]["w"] = json!({"workspace_id":"w","root":"/repos/w"});
        data["sessions"]["holder"] = json!({"session_id":"holder","workspace_id":"w","generation":2});
        data["activity"]["holder"] = json!({"session_id":"holder","generation":2,"last_ms":5000});
        data["leases"]["holder"] = json!({"session_id":"holder","workspace_id":"w","lease_id":"holder","paths":["held"],"generation":2,"expires_at_ms":9999,"status":"active"});
        let mut buckets = [1, 0, 0, 0];
        for (i,&(kind,queued)) in cases.iter().enumerate() {
            let id = format!("s{i}");
            data["sessions"][&id] = json!({"session_id":id,"workspace_id":"w","generation":if kind==0 {1} else {2}});
            if kind != 1 {
                data["activity"][&id] = json!({"session_id":id,"generation":2,"last_ms":5000,"ended":kind==2});
            }
            if kind==3 {
                data["session_liveness"][&id] = json!({"session_id":id,"process":{"pid":1,"start_token":"test"},"status":"exited","generation":2,"observed_at_ms":5000});
            }
            if kind==4 {
                data["leases"][&id] = json!({"session_id":id,"workspace_id":"w","lease_id":id,"paths":[id],"generation":2,"expires_at_ms":9999,"status":"active"});
            }
            buckets[match kind {
                0 => continue,
                2 | 3 => 2,
                _ if queued => 1,
                1 => 3,
                _ => 0,
            }] += 1;
        }
        let mut state:State=serde_json::from_value(data).unwrap();
        for i in (0..cases.len()).filter(|i| cases[*i].1) {
            let refused = json!({"type":"write_refused","session_id":format!("s{i}"),"workspace_id":"w","kind":"conflict","paths":["held"],"at_ms":4000,"generation":2});
            apply(&mut state, &serde_json::from_value(refused).unwrap()).unwrap();
        }
        let s=state_summary(&state,None,0,5000);
        prop_assert_eq!([s.active,s.waiting,s.settled,s.snoozed], buckets);
        prop_assert_eq!(s.total,s.active+s.waiting);
    }
}

fn run(state: &mut State, id: &str, command: Command, now: u64) {
    records::run_ok(state, id, command, now);
}

/// Each session has a repository of its own, so that a summary of the
/// repository tells what that session does.
fn ready() -> State {
    let mut state = records::booted();
    for (session, root) in SESSIONS {
        let workspace = &root[7..];
        run(
            &mut state,
            workspace,
            records::workspace(workspace, root),
            0,
        );
        run(&mut state, session, records::session(session, workspace), 0);
    }
    state
}

fn working(state: &State, session: &str, now: u64) -> bool {
    let (_, root) = SESSIONS.iter().find(|(id, _)| *id == session).unwrap();
    let s = state_summary(state, Some(root), 0, now);
    assert_eq!(s.active + s.snoozed + s.settled, 1, "{s:?}");
    s.active == 1
}

fn edited(state: &mut State, session: &str, now: u64) {
    let command = Command::Observe {
        session_id: session.into(),
        operation_id: format!("op-{session}-{now}"),
        source: "test".into(),
        tool: "Edit".into(),
        paths: vec!["src/a.rs".into()],
        result: ToolResult::Succeeded,
        lease_id: None,
    };
    run(state, &format!("o-{session}-{now}"), command, now);
}

fn prompted(state: &mut State, session: &str, now: u64) {
    let command = Command::SessionPrompt {
        session_id: session.into(),
        summary: format!("request {now}"),
        line_digests: Vec::new(),
    };
    run(state, &format!("p-{session}-{now}"), command, now);
}

fn stopped(state: &mut State, session: &str, now: u64) {
    let command = Command::SessionStop {
        session_id: session.into(),
        failure: None,
        prompt_id: None,
    };
    run(state, &format!("stop-{session}-{now}"), command, now);
}

/// A session whose last tool call is a long command sends nothing while it
/// runs (issue #714). In a reply it counts as working past the 30 minutes
/// after its last step; once the reply stops, it is idle.
#[test]
fn a_session_in_a_long_command_stays_working_until_its_reply_stops() {
    let mut state = ready();
    prompted(&mut state, ALICE, 1_000);
    prompted(&mut state, BOB, 1_000);
    stopped(&mut state, BOB, 1_500);
    edited(&mut state, ALICE, 2_000);
    let later = 2_000 + 3 * HALF_HOUR;
    assert!(working(&state, ALICE, later));
    assert!(!working(&state, BOB, later));
    stopped(&mut state, ALICE, later - 1);
    assert!(!working(&state, ALICE, later));
}

/// Issue #714: Claude Code stops a foreground command after ten minutes, so a
/// session last heard at the start of one is still working then.
#[test]
fn a_session_is_working_for_the_briefing_horizon_after_its_last_hook() {
    let mut state = ready();
    let seen = Command::SessionSeen {
        session_id: BOB.into(),
    };
    run(&mut state, "seen", seen, 1_000);
    assert!(working(&state, BOB, 1_000 + 10 * 60_000));
    assert!(working(&state, BOB, 1_000 + BRIEF_HORIZON_MS));
    assert!(!working(&state, BOB, 1_001 + BRIEF_HORIZON_MS));
}

#[test]
fn a_reattached_session_cannot_resume_a_reply_from_an_earlier_run() {
    let mut state = ready();
    prompted(&mut state, ALICE, 1_000);
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    assert_eq!(state_summary(&state, None, 0, 0), Default::default());
    run(&mut state, "back", records::session(ALICE, "work"), 0);
    edited(&mut state, ALICE, 10);
    assert!(working(&state, ALICE, 10 + HALF_HOUR));
    assert!(!working(&state, ALICE, 11 + HALF_HOUR));
    prompted(&mut state, ALICE, 20 + HALF_HOUR);
    assert!(working(&state, ALICE, 21 + 2 * HALF_HOUR));
}

proptest! {
    #[test]
    fn each_sessions_most_recent_prompt_or_stop_selects_its_idle_limit(
        actions in prop::collection::vec((any::<bool>(), any::<bool>()), 0..17),
        sample_age in 0..=3*TWO_HOURS,
    ) {
        let mut state = ready();
        let mut replying = [false; 2];
        for (i, &(second, starts_reply)) in actions.iter().enumerate() {
            let actor = usize::from(second);
            let act = if starts_reply { prompted } else { stopped };
            act(&mut state, SESSIONS[actor].0, 1_000 + i as u64);
            replying[actor] = starts_reply;
        }
        for (session, _) in SESSIONS {
            edited(&mut state, session, 2_000);
        }
        for age in [HALF_HOUR, HALF_HOUR + 1, TWO_HOURS, TWO_HOURS + 1, sample_age] {
            for (actor, (session, _)) in SESSIONS.into_iter().enumerate() {
                let limit = if replying[actor] { TWO_HOURS } else { HALF_HOUR };
                prop_assert_eq!(working(&state, session, 2_000 + age), age <= limit);
            }
        }
    }
}
