//! Compare observable turn ownership with a single-slot reference on every short schedule.
use super::{ready, run};
use langspan_core::{Command, Event, Outcome, State, apply, expiry_events};

#[derive(Clone, Copy, Debug)]
enum Step {
    Acquire(usize),
    Renew(usize),
    Release(usize),
    Tick,
    Restart,
}

const STEPS: [Step; 8] = [
    Step::Acquire(0),
    Step::Acquire(1),
    Step::Renew(0),
    Step::Renew(1),
    Step::Release(0),
    Step::Release(1),
    Step::Tick,
    Step::Restart,
];

#[derive(Clone, Default)]
struct Reference {
    now: u64,
    generation: u64,
    holder: Option<(String, u64)>,
    last_grant: [String; 2],
}

fn step(state: &mut State, model: &mut Reference, action: Step, depth: usize) {
    let id = format!("op-{depth}");
    let ttl = 2;
    match action {
        Step::Tick => {
            model.now += 1;
            if model
                .holder
                .as_ref()
                .is_some_and(|(_, end)| *end <= model.now)
            {
                model.holder = None;
            }
            for event in expiry_events(state, model.now) {
                apply(state, &event).unwrap();
            }
        }
        Step::Restart => {
            model.generation += 1;
            model.holder = None;
            apply(
                state,
                &Event::Booted {
                    generation: model.generation,
                },
            )
            .unwrap();
        }
        Step::Acquire(actor) | Step::Renew(actor) => {
            let renewing = matches!(action, Step::Renew(_));
            let token = model.last_grant[actor].clone();
            let command = Command::TakeTurn {
                workspace_id: "work".into(),
                onto: "main".into(),
                session_id: Some(format!("actor-{actor}")),
                ttl_ms: ttl,
                turn_id: renewing.then_some(token.clone()),
                queue: None,
            };
            let reply = run(state, &id, command, model.now);
            match (renewing, &model.holder) {
                (false, None) => {
                    assert!(matches!(reply, Outcome::Turn { ref turn } if turn.turn_id == id));
                    model.last_grant[actor] = id.clone();
                    model.holder = Some((id, model.now + ttl));
                }
                (false, Some((owner, _))) => {
                    assert!(
                        matches!(reply, Outcome::TurnBusy { ref holder, .. } if &holder.turn_id == owner)
                    );
                }
                (true, Some((owner, _))) if owner == &token => {
                    assert!(matches!(reply, Outcome::Turn { ref turn } if turn.turn_id == token));
                    model.holder = Some((token, model.now + ttl));
                }
                (true, _) => {
                    assert!(
                        matches!(reply, Outcome::Error { ref code, .. } if code == "turn_lost")
                    );
                }
            }
        }
        Step::Release(actor) => {
            let token = &model.last_grant[actor];
            let should_release = model
                .holder
                .as_ref()
                .is_some_and(|(owner, _)| owner == token);
            let command = Command::ReleaseTurn {
                workspace_id: "work".into(),
                onto: "main".into(),
                turn_id: token.clone(),
                attempts: Vec::new(),
            };
            assert!(
                matches!(run(state, &id, command, model.now), Outcome::TurnReleased { released, .. } if released == should_release)
            );
            if should_release {
                model.holder = None;
            }
        }
    }
    let slot = state.turns().get("work:main");
    assert_eq!(state.turns().len(), usize::from(model.holder.is_some()));
    assert_eq!(
        slot.map(|turn| (&turn.turn_id, turn.expires_at_ms)),
        model.holder.as_ref().map(|(id, end)| (id, *end))
    );
    assert!(slot.is_none_or(|turn| turn.generation == model.generation));
}

fn explore(state: &State, model: &Reference, depth: usize) -> usize {
    if depth == 5 {
        return 1;
    }
    let mut leaves = 0;
    for action in STEPS {
        let mut state = state.clone();
        let mut model = model.clone();
        step(&mut state, &mut model, action, depth);
        leaves += explore(&state, &model, depth + 1);
    }
    leaves
}

#[test]
fn two_clients_agree_on_the_live_turn_on_every_five_step_schedule() {
    let model = Reference {
        generation: 1,
        last_grant: ["never-held-a".into(), "never-held-b".into()],
        ..Reference::default()
    };
    assert_eq!(explore(&ready(), &model, 0), 8usize.pow(5));
}
