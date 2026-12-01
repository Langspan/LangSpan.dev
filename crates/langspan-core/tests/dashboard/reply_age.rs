use super::{AgentState, Command, Event, State, apply, edited, ready, register, row_of, run, view};
use proptest::prelude::*;

const SESSIONS: [&str; 2] = ["claude-code.alice-1234567890", "codex.bob-0987654321"];
const HALF_HOUR: u64 = 30 * 60_000;
const TWO_HOURS: u64 = 2 * 60 * 60_000;

fn prompt(state: &mut State, session: &str, time: u64) {
    run(
        state,
        &format!("p-{time}"),
        Command::SessionPrompt {
            session_id: session.into(),
            summary: format!("request {time}"),
            line_digests: Vec::new(),
        },
        time,
    );
}

#[test]
fn a_prompt_still_counts_one_millisecond_after_the_ordinary_idle_limit() {
    let mut state = ready();
    prompt(&mut state, SESSIONS[0], 1_000);
    assert_eq!(view(&state, 1_000 + HALF_HOUR + 1).active_agents, 1);
}

#[test]
fn a_reattached_session_cannot_resume_a_reply_from_an_earlier_run() {
    let mut state = ready();
    let session = SESSIONS[0];
    prompt(&mut state, session, 1_000);
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    assert_eq!(view(&state, 0).active_agents, 0);
    register(&mut state, session, "work");
    edited(&mut state, session, "src/app.rs", 10);
    assert_eq!(view(&state, 10 + HALF_HOUR).active_agents, 1);
    assert_eq!(view(&state, 10 + HALF_HOUR + 1).active_agents, 0);
    prompt(&mut state, session, 20 + HALF_HOUR);
    assert_eq!(view(&state, 21 + 2 * HALF_HOUR).active_agents, 1);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]
    #[test]
    fn each_sessions_most_recent_prompt_or_stop_selects_its_idle_limit(
        actions in prop::collection::vec((any::<bool>(), any::<bool>()), 0..17),
        sample_age in 0..=3*TWO_HOURS,
    ) {
        let mut state = ready();
        let mut replying = [false; 2];
        for (i, &(second, starts_reply)) in actions.iter().enumerate() {
            let actor = usize::from(second);
            let session = SESSIONS[actor];
            let time = 1_000 + i as u64;
            if starts_reply {
                prompt(&mut state, session, time);
            } else {
                run(&mut state, &format!("stop-{time}"), Command::SessionStop {
                    session_id: session.into(), failure: None, prompt_id: None,
                }, time);
            }
            replying[actor] = starts_reply;
        }
        // A final observed tool step makes both last-activity times known.
        // An observation itself neither starts nor stops a reply.
        let last_step = 2_000;
        for (actor, session) in SESSIONS.iter().enumerate() {
            edited(&mut state, session, &format!("src/{actor}.rs"), last_step);
        }
        for age in [HALF_HOUR, HALF_HOUR + 1, TWO_HOURS, TWO_HOURS + 1, sample_age] {
            let dashboard = view(&state, last_step + age);
            let mut active = 0;
            for (actor, session) in SESSIONS.iter().enumerate() {
                let horizon = if replying[actor] { TWO_HOURS } else { HALF_HOUR };
                let expected = if age <= horizon { AgentState::Active } else { AgentState::Idle };
                let rows = row_of(&dashboard, &format!("local:{session}"));
                prop_assert_eq!(rows.len(), 1);
                prop_assert_eq!(rows[0].state, expected);
                active += u32::from(expected == AgentState::Active);
            }
            prop_assert_eq!(dashboard.active_agents, active);
        }
    }
}
