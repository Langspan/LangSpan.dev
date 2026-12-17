use crate::semantic::*;

const MODULE: &str = "src/core.rs";
const CALLER: &str = "src/status.rs";

fn write(by: &str, path: &str) -> Command {
    Command::AdmitTool {
        session_id: by.into(),
        paths: vec![path.into()],
        ttl_ms: 100,
        operation: ToolIdentity {
            operation_id: "edit".into(),
            source: "test".into(),
            tool: "Edit".into(),
            input_digest: "a".repeat(64),
        },
        base: vec![],
        regions: vec![],
        overwrites: vec![],
        whole_file: vec![],
        keys: vec![],
        called: vec![],
        exclusive_files: false,
        revalidated_from: Vec::new(),
        git_ignored: None,
    }
}

struct Run {
    state: State,
    claims: SemanticClaims,
}

#[derive(Clone, Copy, PartialEq)]
enum SymbolEffect {
    Claim,
    InterfaceChange,
    Body,
}

impl Run {
    fn start(public: bool, effect: SymbolEffect) -> Self {
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        let workspace = Command::WorkspaceRegister {
            workspace_id: "ws".into(),
            root: "/repo".into(),
        };
        let sessions = ["holder", "writer"].map(|id| Command::SessionRegister {
            session_id: id.into(),
            workspace_id: "ws".into(),
            parent: None,
            headless: false,
        });
        for command in [workspace].into_iter().chain(sessions) {
            let decision = decide(&state, &command, "register", 0);
            assert!(!matches!(decision.outcome, Outcome::Error { .. }));
            replay_events(&mut state, &decision.events, None).unwrap();
        }
        let events = decide(&state, &write("holder", MODULE), "lease", 1).events;
        assert!(matches!(events.first(), Some(Event::LeaseGranted { .. })));
        let mut claims = SemanticClaims::default();
        let edits = [SymbolEdit {
            lease_id: "lease",
            path: MODULE,
            symbol: "Clock",
            public,
            claimed: effect == SymbolEffect::Claim,
            interface_changed: effect == SymbolEffect::InterfaceChange,
        }];
        replay_events(&mut state, &events, Some((&mut claims, &edits))).unwrap();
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
            SemanticAdmission {
                claims: Some(&self.claims),
                lookup: None,
                uses: &uses,
            },
        );
        match decision.outcome {
            Outcome::SemanticConflict {
                semantic_status: _,
                holder_session_id,
                symbol,
                edge,
                requested_scope,
                holder_scope,
                retry_after_ms,
                summary,
            } => {
                assert_eq!(holder_session_id, "holder");
                assert_eq!(symbol, reference);
                assert_eq!(
                    edge,
                    SemanticEdge {
                        relation: "uses".into(),
                        symbol: reference.into(),
                        hops: 1,
                    }
                );
                assert_eq!(requested_scope, CALLER);
                assert_eq!(holder_scope, MODULE);
                assert_eq!(retry_after_ms, refusal_retry_after_ms(101, now));
                assert!(summary.contains("holder"));
                assert!(summary.contains(reference));
                assert!(decision.events.is_empty());
                true
            }
            Outcome::Admitted { .. } => false,
            other => panic!("unexpected admission outcome {other:?}"),
        }
    }

    fn transition(&mut self, cmd: Command) {
        let decision = decide(&self.state, &cmd, "transition", 3);
        assert!(!matches!(decision.outcome, Outcome::Error { .. }));
        replay_events(
            &mut self.state,
            &decision.events,
            Some((&mut self.claims, &[])),
        )
        .unwrap();
    }
}

#[test]
fn permission_held_symbol_uses_default_retry_across_expiry() {
    let mut run = Run::start(true, SymbolEffect::Claim);
    run.state
        .permission_holds
        .insert("lease".into(), "swarm".into());
    let usage = [DirectUse {
        workspace: "ws",
        path: CALLER,
        imported_module: Some(MODULE),
        reference: "Clock",
    }];
    for now in [60_000, 101, 100] {
        let decision = decide_with_semantics(
            &run.state,
            &write("writer", CALLER),
            "attempt",
            now,
            SemanticAdmission {
                claims: Some(&run.claims),
                uses: &usage,
                lookup: None,
            },
        );
        let Outcome::SemanticConflict { retry_after_ms, .. } = decision.outcome else {
            panic!("expected a held symbol at {now} ms");
        };
        assert_eq!(retry_after_ms, u64::from(DEFAULT_WAIT_MS), "at {now} ms");
    }
    run.state.permission_holds.remove("lease");
    assert!(!run.blocked("writer", Some(MODULE), "Clock", 60_001));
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
        lease_id: "lease",
        path: MODULE,
        symbol: "Clock",
        public: true,
        claimed: false,
        interface_changed: true,
    };
    assert!(!run.blocked("writer", Some(MODULE), "Clock", 2));
    run.claims.observe_edit(&change);
    assert!(run.blocked("writer", Some(MODULE), "Clock", 2));
    run.transition(Command::Handoff {
        session_id: "holder".into(),
        text: "Take over".into(),
        paths: vec![MODULE.into()],
    });
    run.claims.observe_edit(&change);
    assert!(!run.blocked("writer", Some(MODULE), "Clock", 4));
}

#[test]
fn empty_next_session_notice_keeps_the_hold() {
    let mut run = Run::start(true, SymbolEffect::Claim);
    let notice = Event::MessageSent {
        message: Message {
            message_id: "wake-done".into(),
            workspace_id: "ws".into(),
            from: Some("holder".into()),
            to: Recipient::NextSession { reserved_for: None },
            text: "woke".into(),
            paths: Vec::new(),
            acknowledged: Vec::new(),
            retracted: false,
            remote: false,
            sender_source: Some("wake".into()),
        },
        at_ms: Some(2),
        generation: Some(run.state.generation),
    };
    replay_events(&mut run.state, &[notice], Some((&mut run.claims, &[]))).unwrap();
    assert!(run.blocked("writer", Some(MODULE), "Clock", 3));
}

#[test]
fn rejected_boot_keeps_the_live_claim() {
    let mut run = Run::start(true, SymbolEffect::Claim);
    let boot = Event::Booted {
        generation: run.state.generation,
    };
    assert!(replay_events(&mut run.state, &[boot], Some((&mut run.claims, &[]))).is_err());
    assert!(run.blocked("writer", Some(MODULE), "Clock", 2));
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config {
        failure_persistence: Some(Box::new(proptest::test_runner::FileFailurePersistence::Direct(
            concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/semantic_hold.txt")
        ))),
        ..Default::default()
    })]
    #[test]
    fn only_direct_public_interface_dependencies_block(
        public in proptest::bool::ANY, effect in 0..3u8, import in 0..3u8, referenced in proptest::bool::ANY,
    ) {
        let edit = [SymbolEffect::Claim, SymbolEffect::InterfaceChange, SymbolEffect::Body][effect as usize];
        let run = Run::start(public, edit);
        let target = [Some(MODULE), Some("src/middle.rs"), None][import as usize];
        let name = if referenced { "Clock" } else { "Other" };
        proptest::prop_assert_eq!(run.blocked("writer", target, name, 2), public && effect < 2 && import == 0 && referenced);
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

#[derive(serde::Deserialize)]
struct Vector {
    steps: Vec<VectorStep>,
}

#[derive(serde::Deserialize)]
struct VectorStep {
    name: String,
    now_ms: u64,
    command: Command,
    #[serde(default)]
    edits: Vec<VectorEdit>,
    #[serde(default)]
    uses: Vec<VectorUse>,
    outcome: serde_json::Value,
}

#[derive(serde::Deserialize)]
struct VectorEdit {
    lease_id: String,
    path: String,
    symbol: String,
    public: bool,
    claimed: bool,
    interface_changed: bool,
}

#[derive(serde::Deserialize)]
struct VectorUse {
    workspace: String,
    path: String,
    imported_module: Option<String>,
    reference: String,
}

#[test]
fn semantic_conflict_decision_vector_matches_core() {
    let raw = include_str!("../../tests/golden/semantic-conflict.json");
    let vector: Vector = serde_json::from_str(raw).unwrap();
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    let mut claims = SemanticClaims::default();
    for step in &vector.steps {
        let uses: Vec<DirectUse<'_>> = step
            .uses
            .iter()
            .map(|u| DirectUse {
                workspace: &u.workspace,
                path: &u.path,
                imported_module: u.imported_module.as_deref(),
                reference: &u.reference,
            })
            .collect();
        let edits: Vec<SymbolEdit<'_>> = step
            .edits
            .iter()
            .map(|e| SymbolEdit {
                lease_id: &e.lease_id,
                path: &e.path,
                symbol: &e.symbol,
                public: e.public,
                claimed: e.claimed,
                interface_changed: e.interface_changed,
            })
            .collect();
        let decision = decide_with_semantics(
            &state,
            &step.command,
            &step.name,
            step.now_ms,
            SemanticAdmission {
                claims: (!uses.is_empty()).then_some(&claims),
                lookup: None,
                uses: &uses,
            },
        );
        let got = serde_json::to_value(&decision.outcome).unwrap();
        assert_eq!(got, step.outcome, "step {}", step.name);
        assert!(!got.to_string().contains("-32005"));
        replay_events(&mut state, &decision.events, Some((&mut claims, &edits))).unwrap();
    }
}

#[test]
fn retry_after_ms_clamps_remaining_lease_time_to_wait_bound() {
    assert_eq!(refusal_retry_after_ms(1_000, 1_000), 1);
    assert_eq!(refusal_retry_after_ms(1_050, 1_000), 50);
    assert_eq!(
        refusal_retry_after_ms(61_000, 1_000),
        u64::from(MAX_WAIT_MS)
    );
}
