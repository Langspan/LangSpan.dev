#[path = "../../tests/support/records.rs"]
mod records;

use super::*;
use proptest::prelude::*;

const MODULE: &str = "src/core.rs";
const CALLER: &str = "src/status.rs";

fn write(by: &str, path: &str) -> Command {
    records::AdmitTool::default().of(
        by,
        vec![path.into()],
        100,
        records::tool("edit", "test", "Edit", "a".repeat(64)),
    )
}

struct Run {
    state: State,
    claims: SemanticClaims,
}

impl Run {
    fn start(public: bool, effect: SymbolEffect) -> Self {
        let mut state = records::ready_with("ws", "/repo", &["holder", "writer"]);
        let (_, events) = records::run_events(&mut state, "lease", write("holder", MODULE), 1);
        assert!(matches!(events.first(), Some(Event::LeaseGranted { .. })));
        let mut claims = SemanticClaims::default();
        for event in &events {
            claims.observe(
                event,
                &[SymbolEdit {
                    path: MODULE,
                    symbol: "Clock",
                    public,
                    effect,
                }],
            );
        }
        Self { state, claims }
    }

    fn blocked(&self, by: &str, module: Option<&str>, reference: &str, now: u64) -> bool {
        let uses = [DirectUse {
            workspace: "ws",
            path: CALLER,
            imported_module: module,
            reference,
        }];
        let decision = decide_with_semantics(
            &self.state,
            &write(by, CALLER),
            "attempt",
            now,
            SemanticAdmission::Enabled {
                claims: &self.claims,
                uses: &uses,
            },
        );
        match decision.outcome {
            Outcome::Conflict { holders } => {
                assert_eq!(holders[0].session_id, "holder");
                assert!(decision.events.is_empty());
                true
            }
            Outcome::Admitted { .. } => false,
            other => panic!("unexpected admission outcome {other:?}"),
        }
    }

    fn transition(&mut self, cmd: Command) {
        let (outcome, events) = records::run_events(&mut self.state, "transition", cmd, 3);
        records::ok(outcome);
        for event in &events {
            self.claims.observe(event, &[]);
        }
    }
}

#[test]
fn exported_claim_holds_before_any_notice_and_on_retry() {
    let run = Run::start(true, SymbolEffect::Claim);
    for now in [2, 3, 100] {
        assert!(run.blocked("writer", Some(MODULE), "Clock", now));
    }
    assert!(!run.blocked("writer", Some(MODULE), "Clock", 101));
    assert!(!run.blocked("holder", Some(MODULE), "Clock", 2));
    assert!(matches!(
        decide(&run.state, &write("writer", CALLER), "off", 2).outcome,
        Outcome::Admitted { .. }
    ));
}

#[test]
fn later_interface_mutation_holds_only_until_its_lease_hands_off() {
    let mut run = Run::start(true, SymbolEffect::Body);
    let change = SymbolEdit {
        path: MODULE,
        symbol: "Clock",
        public: true,
        effect: SymbolEffect::InterfaceChange,
    };
    assert!(!run.blocked("writer", Some(MODULE), "Clock", 2));
    run.claims.observe_edit("lease", &change);
    assert!(run.blocked("writer", Some(MODULE), "Clock", 2));
    run.transition(Command::Handoff {
        session_id: "holder".into(),
        text: "Take over".into(),
        paths: vec![MODULE.into()],
    });
    run.claims.observe_edit("lease", &change);
    assert!(!run.blocked("writer", Some(MODULE), "Clock", 4));
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: Some(Box::new(proptest::test_runner::FileFailurePersistence::Direct(
            concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/semantic_hold.txt")
        ))),
        ..ProptestConfig::default()
    })]
    #[test]
    fn only_direct_public_interface_dependencies_block(
        public in any::<bool>(), effect in 0..3u8, import in 0..3u8, referenced in any::<bool>(),
    ) {
        let edit = [SymbolEffect::Claim, SymbolEffect::InterfaceChange, SymbolEffect::Body][effect as usize];
        let run = Run::start(public, edit);
        let target = [Some(MODULE), Some("src/middle.rs"), None][import as usize];
        let name = if referenced { "Clock" } else { "Other" };
        prop_assert_eq!(run.blocked("writer", target, name, 2), public && effect < 2 && import == 0 && referenced);
    }
}

#[test]
fn model_release_and_handoff_clear_the_hold_at_the_next_decision() {
    for effect in [SymbolEffect::Claim, SymbolEffect::InterfaceChange] {
        for transition in [
            Command::Complete {
                session_id: "holder".into(),
                lease_id: "lease".into(),
            },
            Command::Handoff {
                session_id: "holder".into(),
                text: "Take over".into(),
                paths: vec![MODULE.into()],
            },
            Command::SessionEnd {
                session_id: "holder".into(),
                trail: None,
            },
        ] {
            for retries in 0..=3 {
                let mut run = Run::start(true, effect);
                for _ in 0..=retries {
                    assert!(run.blocked("writer", Some(MODULE), "Clock", 2));
                }
                run.transition(transition.clone());
                assert!(!run.blocked("writer", Some(MODULE), "Clock", 4));
            }
        }
    }
}
