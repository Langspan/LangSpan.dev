//! Properties of `decide` and `apply` over generated command sequences
//! (issue #336). Each case registers two workspaces and four sessions, then
//! runs a generated sequence of admissions (manual and by a tool), completions,
//! intents, re-registrations, daemon restarts, clock advances and retries,
//! deciding each as the store does: the expiry events due at a command's time
//! first, then the command's own events. Four invariants are checked:
//!
//! 1. `apply` accepts every event `decide` and `expiry_events` return.
//! 2. Folding the event log, read back from JSON as the store reads it, gives
//!    the same `State` as applying each event as it was decided.
//! 3. A request whose first answer granted or completed a lease, decided
//!    again under its ID, is not a second admission and does not change the
//!    leases. Replaying the recorded answer is the store's job (its request
//!    receipts); this is the core's half: a retry that reaches `decide`
//!    cannot grant twice. Deciding is also a function of its inputs: the
//!    same state, command, ID and time give the same decision.
//! 4. A file in a workspace has live leases of at most one session, and a
//!    manual admission is the only live lease on its files. (A host's tool
//!    call is not held back by an earlier tool call of its own session, so
//!    one session can hold two tool leases on a file; ADR 0001.)
//! 5. A lease is never removed and only its status changes, once, from
//!    active to completed, expired or invalidated; an active lease is of the
//!    current generation.
//! 6. A held write always ends: once a command is decided, no active lease
//!    is past its deadline, the expiry events are then empty, and at the
//!    latest deadline every lease has ended.
//! 7. A snapshot, through JSON, gives back the state, and a snapshot taken at
//!    any point of the log, followed by the rest of the log, gives the same
//!    state as the whole log: what compaction relies on.
//! 8. A refused event leaves the state unchanged (issue #775).
//! 9. A boot must advance the generation.
//! 10. A workspace has at most one push turn per target, and each line of
//!     waiting landings stays within its bound, each ticket once.
//! 11. A turn taken while landings wait goes to the first of them.
//! 12. A reserved number is above every earlier one of its key.
//!
//! [docs/invariants.md](../../../docs/invariants.md) lists each invariant and
//! where it is relied on. A failing case is saved under `proptest-regressions/properties.txt` and
//! replayed first on every later run; commit that file with the fix.

use langspan_core::{
    Command, Decision, Event, Lease, LeaseStatus, MAX_TURN_QUEUE, Outcome, Reservation,
    SnapshotRecord, State, ToolIdentity, TurnQueueing, apply, decide, expiry_events,
};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestCaseError};
use std::collections::BTreeMap;

const WORKSPACES: [(&str, &str); 2] = [("w1", "/repos/w1"), ("w2", "/repos/w2")];
/// Each session and its workspace: three share `w1`, so they contend.
const SESSIONS: [(&str, &str); 4] = [("s0", "w1"), ("s1", "w1"), ("s2", "w1"), ("s3", "w2")];
const PATHS: [&str; 3] = ["src/a.rs", "src/b.rs", "src/c.rs"];
const ONTO: [&str; 2] = ["main", "trunk"];
const KEYS: [&str; 2] = ["adr", "migration"];

#[derive(Debug, Clone)]
enum Step {
    /// A session registers again, as a host does after a restart.
    Register {
        session: usize,
    },
    Admit {
        session: usize,
        /// A nonempty subset of `PATHS`, as a bit set.
        paths: u8,
        ttl_ms: u64,
        tool: bool,
    },
    /// Complete the lease granted `lease`-th (modulo how many were granted),
    /// as `session`, which may not hold it.
    Complete {
        session: usize,
        lease: usize,
    },
    Intent {
        session: usize,
        paths: u8,
    },
    Advance {
        ms: u64,
    },
    /// A landing of `session` asks for the push turn of `ONTO[onto]` in its
    /// workspace: a new turn, the one held there again (`renew`), or a
    /// place in line for `wait_ms`.
    Turn {
        session: usize,
        onto: usize,
        ttl_ms: u64,
        renew: bool,
        wait_ms: Option<u64>,
    },
    /// The turn held for `ONTO[onto]` in `w1` is released.
    Release {
        onto: usize,
    },
    /// The landing `place`-th in line (modulo its length) for `ONTO[onto]`
    /// in `w1` asks again, as a waiting landing does.
    AskAgain {
        onto: usize,
        place: usize,
    },
    /// `session` takes the next number of `KEYS[key]`.
    Reserve {
        session: usize,
        key: usize,
    },
    /// The daemon restarts: the store records the next generation.
    Boot,
    /// The previous command again, under its request ID, at the same time.
    Retry,
}

fn step() -> impl Strategy<Value = Step> {
    let session = 0..SESSIONS.len();
    let paths = 1_u8..(1 << PATHS.len());
    prop_oneof![
        2 => session.clone().prop_map(|session| Step::Register { session }),
        6 => (session.clone(), paths.clone(), 1_u64..=400, any::<bool>()).prop_map(
            |(session, paths, ttl_ms, tool)| Step::Admit { session, paths, ttl_ms, tool }
        ),
        3 => (session.clone(), 0_usize..8)
            .prop_map(|(session, lease)| Step::Complete { session, lease }),
        1 => (session.clone(), paths).prop_map(|(session, paths)| Step::Intent { session, paths }),
        3 => (
            session.clone(),
            0..ONTO.len(),
            1_u64..=400,
            any::<bool>(),
            prop::option::of(1_u64..=400),
        )
            .prop_map(|(session, onto, ttl_ms, renew, wait_ms)| Step::Turn {
                session,
                onto,
                ttl_ms,
                renew,
                wait_ms,
            }),
        1 => (0..ONTO.len()).prop_map(|onto| Step::Release { onto }),
        2 => (0..ONTO.len(), 0_usize..8).prop_map(|(onto, place)| Step::AskAgain { onto, place }),
        1 => (session, 0..KEYS.len()).prop_map(|(session, key)| Step::Reserve { session, key }),
        3 => (1_u64..=300).prop_map(|ms| Step::Advance { ms }),
        1 => Just(Step::Boot),
        2 => Just(Step::Retry),
    ]
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    prop::collection::vec(step(), 1..40)
}

fn chosen(paths: u8) -> Vec<String> {
    PATHS
        .iter()
        .enumerate()
        .filter(|(index, _)| paths & (1 << index) != 0)
        .map(|(_, path)| (*path).to_owned())
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    ApplyAccepts,
    ReplaySame,
    RetryKeepsFirst,
    OneHolder,
    LeaseLifecycle,
    ExpiryEnds,
    SnapshotSame,
    RefusalUnchanged,
    Turns,
    Reservations,
}

/// The store's loop: decide, then apply what was decided, keeping the log.
struct Run {
    check: Check,
    state: State,
    log: Vec<Event>,
    now_ms: u64,
    next_id: u64,
    granted: Vec<String>,
    /// The last command decided, its ID, the state and time it was decided
    /// against and its decision, for `Step::Retry`.
    last: Option<(Command, String, State, u64, Decision)>,
}

impl Run {
    fn new(check: Check) -> Result<Self, TestCaseError> {
        let mut run = Run {
            check,
            state: State::default(),
            log: Vec::new(),
            now_ms: 0,
            next_id: 0,
            granted: Vec::new(),
            last: None,
        };
        run.record(Event::Booted { generation: 1 })?;
        for (workspace_id, root) in WORKSPACES {
            run.decide(Command::WorkspaceRegister {
                workspace_id: workspace_id.into(),
                root: root.into(),
            })?;
        }
        for session in 0..SESSIONS.len() {
            run.decide(register(session))?;
        }
        Ok(run)
    }

    fn record(&mut self, event: Event) -> Result<(), TestCaseError> {
        if let Err(error) = apply(&mut self.state, &event) {
            // Property 1. Every other check needs the events applied too.
            return Err(TestCaseError::fail(format!(
                "apply refused a decided event: {}: {}: {event:?}",
                error.code, error.message
            )));
        }
        self.log.push(event);
        Ok(())
    }

    fn decide(&mut self, command: Command) -> Result<(), TestCaseError> {
        self.next_id += 1;
        let id = format!("r{}", self.next_id);
        for event in expiry_events(&self.state, self.now_ms) {
            self.record(event)?;
        }
        if self.check == Check::ExpiryEnds {
            self.none_due()?;
        }
        let before = self.state.clone();
        let decision = decide(&self.state, &command, &id, self.now_ms);
        if self.check == Check::Turns {
            self.no_jumping(&decision)?;
        }
        if let Outcome::Admitted { lease } = &decision.outcome {
            self.granted.push(lease.lease_id.clone());
        }
        for event in decision.events.clone() {
            self.record(event)?;
        }
        self.last = Some((command, id, before, self.now_ms, decision));
        Ok(())
    }

    fn retry(&mut self) -> Result<(), TestCaseError> {
        let Some((command, id, before, at_ms, first)) = self.last.clone() else {
            return Ok(());
        };
        if self.check == Check::RetryKeepsFirst {
            let again = decide(&before, &command, &id, at_ms);
            prop_assert_eq!(&again, &first, "the same inputs decided differently");
        }
        for event in expiry_events(&self.state, self.now_ms) {
            self.record(event)?;
        }
        let leases = self.state.leases.clone();
        let retry = decide(&self.state, &command, &id, self.now_ms);
        for event in retry.events.clone() {
            self.record(event)?;
        }
        // A refusal leaves nothing to keep: decided again once the holder is
        // gone, the request is admitted. The store answers that retry from
        // its receipt and never decides it again.
        let kept = matches!(
            first.outcome,
            Outcome::Admitted { .. } | Outcome::Completed { .. }
        );
        if self.check == Check::RetryKeepsFirst && kept {
            prop_assert!(
                !matches!(retry.outcome, Outcome::Admitted { .. }),
                "request {id} was admitted twice: first {:?}, retry {:?}",
                first.outcome,
                retry.outcome
            );
            prop_assert_eq!(
                &self.state.leases,
                &leases,
                "a retry of {} changed the leases",
                id
            );
        }
        Ok(())
    }

    fn step(&mut self, step: &Step) -> Result<(), TestCaseError> {
        match *step {
            Step::Register { session } => self.decide(register(session)),
            Step::Admit {
                session,
                paths,
                ttl_ms,
                tool,
            } => {
                let session_id = SESSIONS[session].0.to_owned();
                let paths = chosen(paths);
                self.decide(if tool {
                    Command::AdmitTool {
                        session_id,
                        paths,
                        ttl_ms,
                        operation: ToolIdentity {
                            operation_id: format!("op{}", self.next_id + 1),
                            source: "test".into(),
                            tool: "Edit".into(),
                            input_digest: "a".repeat(64),
                        },
                        base: Vec::new(),
                        regions: Vec::new(),
                        overwrites: Vec::new(),
                        whole_file: Vec::new(),
                        keys: Vec::new(),
                        called: Vec::new(),
                    }
                } else {
                    Command::Admit {
                        session_id,
                        paths,
                        ttl_ms,
                    }
                })
            }
            Step::Complete { session, lease } => {
                let lease_id = if self.granted.is_empty() {
                    "none".to_owned()
                } else {
                    self.granted[lease % self.granted.len()].clone()
                };
                self.decide(Command::Complete {
                    session_id: SESSIONS[session].0.into(),
                    lease_id,
                })
            }
            Step::Intent { session, paths } => self.decide(Command::IntentSet {
                session_id: SESSIONS[session].0.into(),
                paths: chosen(paths),
                summary: "change the parser".into(),
            }),
            Step::Turn {
                session,
                onto,
                ttl_ms,
                renew,
                wait_ms,
            } => {
                let (session_id, workspace_id) = SESSIONS[session];
                let turn_id = self.held(workspace_id, ONTO[onto]).filter(|_| renew);
                let ticket = format!("r{}", self.next_id + 1);
                self.decide(Command::TakeTurn {
                    workspace_id: workspace_id.into(),
                    onto: ONTO[onto].into(),
                    session_id: Some(session_id.into()),
                    ttl_ms,
                    turn_id,
                    queue: wait_ms.map(|wait_ms| TurnQueueing {
                        ticket,
                        wait_ms,
                        joined: false,
                    }),
                })
            }
            Step::Release { onto } => {
                let turn_id = self.held("w1", ONTO[onto]).unwrap_or_else(|| "none".into());
                self.decide(Command::ReleaseTurn {
                    workspace_id: "w1".into(),
                    onto: ONTO[onto].into(),
                    turn_id,
                    attempts: Vec::new(),
                })
            }
            Step::AskAgain { onto, place } => {
                let line = self.state.turn_queues().values().flatten();
                let line: Vec<_> = line
                    .filter(|waiter| waiter.workspace_id == "w1" && waiter.onto == ONTO[onto])
                    .cloned()
                    .collect();
                let Some(waiter) = line.get(place % line.len().max(1)) else {
                    return Ok(());
                };
                self.decide(Command::TakeTurn {
                    workspace_id: "w1".into(),
                    onto: ONTO[onto].into(),
                    session_id: waiter.session_id.clone(),
                    ttl_ms: 200,
                    turn_id: None,
                    queue: Some(TurnQueueing {
                        ticket: waiter.ticket.clone(),
                        wait_ms: 400,
                        joined: true,
                    }),
                })
            }
            Step::Reserve { session, key } => self.decide(Command::Reserve {
                session_id: SESSIONS[session].0.into(),
                key: KEYS[key].into(),
                after: 0,
            }),
            Step::Advance { ms } => {
                self.now_ms += ms;
                Ok(())
            }
            Step::Boot => {
                let generation = self.state.generation + 1;
                self.last = None;
                self.record(Event::Booted { generation })
            }
            Step::Retry => self.retry(),
        }
    }

    /// Property 4, at the current time.
    fn one_holder(&self) -> Result<(), TestCaseError> {
        let mut holders: BTreeMap<(&str, &str), Vec<(&str, bool)>> = BTreeMap::new();
        for lease in self.state.leases.values().filter(|lease| {
            lease.status == LeaseStatus::Active
                && lease.generation == self.state.generation
                && lease.expires_at_ms > self.now_ms
        }) {
            for path in &lease.paths {
                holders
                    .entry((&lease.workspace_id, path))
                    .or_default()
                    .push((&lease.session_id, lease.operation.is_some()));
            }
        }
        for ((workspace, path), leases) in holders {
            let (first, _) = leases[0];
            prop_assert!(
                leases.iter().all(|(session, _)| *session == first),
                "{workspace}:{path} has live leases of more than one session: {leases:?}"
            );
            prop_assert!(
                leases.len() == 1 || leases.iter().all(|(_, tool)| *tool),
                "{workspace}:{path} has a manual lease beside another live lease: {leases:?}"
            );
        }
        Ok(())
    }

    /// The ID of the push turn held for `onto` in `workspace`, if one is.
    fn held(&self, workspace: &str, onto: &str) -> Option<String> {
        let mut turns = self.state.turns().values();
        turns
            .find(|turn| turn.workspace_id == workspace && turn.onto == onto)
            .map(|turn| turn.turn_id.clone())
    }

    /// Property 10, after a step: at most one turn per workspace and
    /// target, each of the current generation with a later deadline, and
    /// each line within its bound, once each, of the current generation.
    fn turns(&self) -> Result<(), TestCaseError> {
        let mut targets = BTreeMap::new();
        for turn in self.state.turns().values() {
            let target = (&turn.workspace_id, &turn.onto);
            prop_assert!(
                targets.insert(target, &turn.turn_id).is_none(),
                "two turns for {target:?}"
            );
            prop_assert_eq!(turn.generation, self.state.generation);
            prop_assert!(turn.expires_at_ms > turn.taken_ms, "{turn:?} ends as taken");
        }
        for (key, line) in self.state.turn_queues() {
            prop_assert!(
                line.len() <= MAX_TURN_QUEUE,
                "{key} has {} waiting",
                line.len()
            );
            let mut tickets: Vec<&str> = line.iter().map(|w| w.ticket.as_str()).collect();
            tickets.sort_unstable();
            tickets.dedup();
            prop_assert_eq!(tickets.len(), line.len(), "a ticket waits twice in {}", key);
            for waiter in line {
                prop_assert_eq!(waiter.generation, self.state.generation);
                let holder = targets.get(&(&waiter.workspace_id, &waiter.onto));
                prop_assert!(
                    holder != Some(&&waiter.ticket),
                    "{} holds the turn and waits for it",
                    waiter.ticket
                );
            }
        }
        Ok(())
    }

    /// Property 11, for one decision: a turn taken while landings wait in
    /// line for it goes to the first of them.
    fn no_jumping(&self, decision: &Decision) -> Result<(), TestCaseError> {
        for event in &decision.events {
            let Event::TurnTaken { turn } = event else {
                continue;
            };
            let first = self
                .state
                .turn_queues()
                .values()
                .flatten()
                .filter(|w| w.workspace_id == turn.workspace_id && w.onto == turn.onto)
                .filter(|w| w.generation == self.state.generation)
                .find(|w| w.deadline_ms > self.now_ms && w.seen_until_ms > self.now_ms);
            if let Some(first) = first {
                prop_assert_eq!(
                    &turn.turn_id,
                    &first.ticket,
                    "{} took the turn ahead of {}",
                    &turn.turn_id,
                    &first.ticket
                );
            }
        }
        Ok(())
    }

    /// Property 12, over the log: each key's reserved numbers, in log
    /// order, strictly increase in its scope.
    fn reservations(&self) -> Result<(), TestCaseError> {
        let mut highest: BTreeMap<(&str, &str), u64> = BTreeMap::new();
        for event in &self.log {
            let Event::Reserved { reservation } = event else {
                continue;
            };
            let key = (reservation.scope.as_str(), reservation.key.as_str());
            let last = highest.insert(key, reservation.number).unwrap_or(0);
            prop_assert!(
                reservation.number > last,
                "{key:?} handed out {} after {last}",
                reservation.number
            );
        }
        Ok(())
    }

    /// Property 5, from the leases before a step to the leases after it.
    fn lifecycle(
        &self,
        before: &BTreeMap<String, Lease>,
        generation: u64,
    ) -> Result<(), TestCaseError> {
        for (id, old) in before {
            let Some(new) = self.state.leases.get(id) else {
                return Err(TestCaseError::fail(format!("lease {id} was removed")));
            };
            let unchanged = Lease {
                status: new.status.clone(),
                ..old.clone()
            };
            prop_assert_eq!(new, &unchanged, "lease {} changed more than its status", id);
            prop_assert!(
                old.status == new.status || old.status == LeaseStatus::Active,
                "lease {id} left a final status: {:?} to {:?}",
                old.status,
                new.status
            );
        }
        prop_assert!(
            self.state.generation >= generation,
            "the generation went back from {generation} to {}",
            self.state.generation
        );
        for lease in self.state.leases.values() {
            prop_assert!(
                lease.status != LeaseStatus::Active || lease.generation == self.state.generation,
                "lease {} is active from generation {} in generation {}",
                lease.lease_id,
                lease.generation,
                self.state.generation
            );
        }
        Ok(())
    }

    /// Property 6, once the expiry events due now are applied.
    fn none_due(&self) -> Result<(), TestCaseError> {
        let due: Vec<&str> = self
            .state
            .leases
            .values()
            .filter(|lease| lease.status == LeaseStatus::Active)
            .filter(|lease| lease.expires_at_ms <= self.now_ms)
            .map(|lease| lease.lease_id.as_str())
            .collect();
        prop_assert!(
            due.is_empty(),
            "leases past their deadline stay active: {due:?}"
        );
        let mut turns = self.state.turns().values();
        let late = turns.find(|turn| turn.expires_at_ms <= self.now_ms);
        prop_assert!(late.is_none(), "a turn outlives its deadline: {late:?}");
        let again = expiry_events(&self.state, self.now_ms);
        prop_assert!(again.is_empty(), "expiry events repeat: {again:?}");
        Ok(())
    }

    /// Property 6 at the end: at the latest deadline, every lease has ended.
    fn all_end(&mut self) -> Result<(), TestCaseError> {
        let leases = self.state.leases.values().map(|lease| lease.expires_at_ms);
        let turns = self.state.turns().values().map(|turn| turn.expires_at_ms);
        self.now_ms = self.now_ms.max(leases.chain(turns).max().unwrap_or(0));
        for event in expiry_events(&self.state, self.now_ms) {
            self.record(event)?;
        }
        let held: Vec<&str> = self
            .state
            .leases
            .values()
            .filter(|lease| lease.status == LeaseStatus::Active)
            .map(|lease| lease.lease_id.as_str())
            .collect();
        prop_assert!(held.is_empty(), "leases never end: {held:?}");
        let turns = &self.state.turns();
        prop_assert!(turns.is_empty(), "turns never end: {turns:?}");
        Ok(())
    }

    /// Property 7: a snapshot after the first `at` events, read back from
    /// JSON, then the rest of the log, folds to the state.
    fn snapshot_same(&self, at: prop::sample::Index) -> Result<(), TestCaseError> {
        let at = at.index(self.log.len() + 1);
        let mut state = State::default();
        for event in self.log.iter().take(at) {
            apply(&mut state, event).map_err(|e| TestCaseError::fail(e.message))?;
        }
        let snapshot = serde_json::to_string(&SnapshotRecord::of(&state))
            .map_err(|e| TestCaseError::fail(format!("the snapshot serializes: {e}")))?;
        let read: SnapshotRecord = serde_json::from_str(&snapshot)
            .map_err(|e| TestCaseError::fail(format!("the snapshot reads back: {e}")))?;
        let mut state = read.into_state();
        for (index, event) in self.log.iter().enumerate().skip(at) {
            apply(&mut state, event).map_err(|e| {
                TestCaseError::fail(format!("event {index} after a snapshot: {}", e.message))
            })?;
        }
        prop_assert_eq!(&state, &self.state, "snapshot at event {}", at);
        Ok(())
    }

    /// Property 8: each logged event applied again, to an empty state and to
    /// the state after each step, is accepted or refused with the state
    /// unchanged.
    fn refusal_unchanged(&self, states: &[State]) -> Result<(), TestCaseError> {
        for start in std::iter::once(&State::default()).chain(states) {
            for (index, event) in self.log.iter().enumerate() {
                let mut state = start.clone();
                if let Err(error) = apply(&mut state, event) {
                    prop_assert!(
                        &state == start,
                        "refusing event {index} ({}) changed the state: {event:?}",
                        error.message
                    );
                }
            }
        }
        Ok(())
    }

    /// Property 2: the log, through JSON, folds to the state.
    fn replay_same(&self) -> Result<(), TestCaseError> {
        let mut replayed = State::default();
        for (index, event) in self.log.iter().enumerate() {
            let text = serde_json::to_string(event).expect("an event serializes");
            let read: Event = serde_json::from_str(&text)
                .map_err(|e| TestCaseError::fail(format!("event {index} reads back: {e}")))?;
            apply(&mut replayed, &read).map_err(|e| {
                TestCaseError::fail(format!("event {index} replays: {}: {read:?}", e.message))
            })?;
        }
        prop_assert_eq!(&replayed, &self.state);
        Ok(())
    }
}

fn register(session: usize) -> Command {
    let (session_id, workspace_id) = SESSIONS[session];
    Command::SessionRegister {
        session_id: session_id.into(),
        workspace_id: workspace_id.into(),
        parent: None,
        headless: false,
    }
}

fn run(check: Check, steps: &[Step]) -> Result<Run, TestCaseError> {
    let mut run = Run::new(check)?;
    let mut states = Vec::new();
    for step in steps {
        let (before, generation) = (run.state.leases.clone(), run.state.generation);
        run.step(step)?;
        match check {
            Check::OneHolder => run.one_holder()?,
            Check::LeaseLifecycle => run.lifecycle(&before, generation)?,
            Check::Turns => run.turns()?,
            Check::RefusalUnchanged => states.push(run.state.clone()),
            _ => {}
        }
    }
    match check {
        Check::ReplaySame => run.replay_same()?,
        Check::ExpiryEnds => run.all_end()?,
        Check::RefusalUnchanged => run.refusal_unchanged(&states)?,
        Check::Reservations => run.reservations()?,
        _ => {}
    }
    Ok(run)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties.txt"
        )))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn apply_accepts_every_decided_event(steps in steps()) {
        run(Check::ApplyAccepts, &steps)?;
    }

    #[test]
    fn replaying_the_log_gives_the_same_state(steps in steps()) {
        run(Check::ReplaySame, &steps)?;
    }

    #[test]
    fn a_repeated_request_id_keeps_the_first_answer(steps in steps()) {
        run(Check::RetryKeepsFirst, &steps)?;
    }

    #[test]
    fn a_file_has_at_most_one_live_holder(steps in steps()) {
        run(Check::OneHolder, &steps)?;
    }

    #[test]
    fn a_lease_only_ends_and_ends_once(steps in steps()) {
        run(Check::LeaseLifecycle, &steps)?;
    }

    #[test]
    fn a_held_write_always_ends(steps in steps()) {
        run(Check::ExpiryEnds, &steps)?;
    }

    #[test]
    fn a_snapshot_and_the_rest_of_the_log_give_the_same_state(
        steps in steps(),
        at in any::<prop::sample::Index>(),
    ) {
        run(Check::SnapshotSame, &steps)?.snapshot_same(at)?;
    }

    #[test]
    fn a_refused_event_leaves_the_state_unchanged(steps in steps()) {
        run(Check::RefusalUnchanged, &steps)?;
    }

    #[test]
    fn one_push_turn_per_target_and_nobody_jumps_the_line(steps in steps()) {
        run(Check::Turns, &steps)?;
    }

    #[test]
    fn a_reserved_number_is_never_handed_out_twice(steps in steps()) {
        run(Check::Reservations, &steps)?;
    }
}

/// Property 8, every case up to a bound for one counter: a reservation is
/// accepted exactly when its number is above the key's highest, and a
/// refused one creates no scope or key.
#[test]
fn a_refused_reservation_leaves_the_counters_unchanged() {
    let reserved = |number: u64| Event::Reserved {
        reservation: Reservation {
            scope: "w1".into(),
            key: "adr".into(),
            number,
            session_id: "s0".into(),
            workspace_id: "w1".into(),
            at_ms: 0,
        },
    };
    for highest in 0..3_u64 {
        let mut start = Run::new(Check::ApplyAccepts).expect("a run starts").state;
        if highest > 0 {
            apply(&mut start, &reserved(highest)).expect("the first number is taken");
        }
        for number in 0..4_u64 {
            let mut state = start.clone();
            let result = apply(&mut state, &reserved(number));
            assert_eq!(result.is_ok(), number > highest, "{number} after {highest}");
            if result.is_err() {
                assert!(
                    state == start,
                    "refusing {number} after {highest} changed the state"
                );
            }
        }
    }
}

/// Property 9, every case up to a bound: a boot is accepted exactly when it
/// names a later generation, and a refused one leaves the state unchanged.
#[test]
fn a_boot_must_advance_the_generation() {
    for from in 0..4_u64 {
        for to in 0..4_u64 {
            let mut state = State::default();
            state.set_generation(from);
            let before = state.clone();
            let result = apply(&mut state, &Event::Booted { generation: to });
            assert_eq!(result.is_ok(), to > from, "a boot from {from} to {to}");
            let expected = if to > from { to } else { from };
            assert_eq!(state.generation, expected, "a boot from {from} to {to}");
            if to <= from {
                assert_eq!(state, before, "a refused boot from {from} to {to}");
            }
        }
    }
}
