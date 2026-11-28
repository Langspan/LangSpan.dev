//! The embedding API of `docs/protocol/embedding.md` (issue #632): a host
//! that links the core keeps its own log, logs due expiries before each
//! decision, persists each decision's events before it applies them, and
//! rebuilds the same state by replaying them. In process: no store, socket
//! or clock.

use langspan_core::{Command, Event, Outcome, RecordedEvent, State, apply, decide, expiry_events};

/// The guide's host: one writer, an append-only log, and the state folded
/// from it. A real host writes `log` to durable storage.
struct Host {
    state: State,
    log: Vec<RecordedEvent>,
}

impl Host {
    fn boot() -> Self {
        let mut host = Self {
            state: State::default(),
            log: Vec::new(),
        };
        host.commit(vec![Event::Booted { generation: 1 }]);
        host
    }

    fn commit(&mut self, events: Vec<Event>) {
        for event in events {
            let seq = self.log.len() as u64 + 1;
            self.log.push(RecordedEvent {
                seq,
                event: event.clone(),
            });
            apply(&mut self.state, &event).expect("the core accepts its own event");
        }
    }

    fn handle(&mut self, request_id: &str, command: Command, now_ms: u64) -> Outcome {
        let due = expiry_events(&self.state, now_ms);
        self.commit(due);
        let decision = decide(&self.state, &command, request_id, now_ms);
        self.commit(decision.events);
        decision.outcome
    }
}

fn admit(session: &str) -> Command {
    Command::Admit {
        session_id: session.into(),
        paths: vec!["src/api.rs".into()],
        ttl_ms: 1_000,
    }
}

#[test]
fn a_host_drives_decide_and_apply_and_replays_to_the_same_state() {
    let mut host = Host::boot();
    let register = Command::WorkspaceRegister {
        workspace_id: "app".into(),
        root: "/work/app".into(),
    };
    assert!(matches!(
        host.handle("r-1", register, 0),
        Outcome::Workspace { .. }
    ));
    for (id, session) in [("r-2", "host.alice"), ("r-3", "host.bob")] {
        let command = Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "app".into(),
            parent: None,
            headless: false,
        };
        assert!(matches!(
            host.handle(id, command, 0),
            Outcome::Session { .. }
        ));
    }
    assert!(matches!(
        host.handle("r-4", admit("host.alice"), 10),
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        host.handle("r-5", admit("host.bob"), 20),
        Outcome::Conflict { .. }
    ));
    // Alice's lease ends at 1,010. The host logs its expiry before the next
    // decision, so Bob is admitted at that time.
    assert!(matches!(
        host.handle("r-6", admit("host.bob"), 1_010),
        Outcome::Admitted { .. }
    ));
    assert!(host.log.iter().any(|recorded| matches!(
        &recorded.event,
        Event::LeaseExpired { lease_id } if lease_id == "r-4"
    )));

    let mut replayed = State::default();
    for recorded in &host.log {
        apply(&mut replayed, &recorded.event).expect("a stored event replays");
    }
    assert_eq!(replayed, host.state);
}
