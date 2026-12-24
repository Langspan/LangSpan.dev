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
//!    file has at most one live manual lease. Its holder may also have tool leases.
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
//! 13. Each kept list stays within its bound (C11).
//!
//! [docs/invariants.md](../../../docs/invariants.md) lists each invariant and
//! where it is relied on. A failing case is saved under `proptest-regressions/properties.txt` and
//! replayed first on every later run; commit that file with the fix.

use langspan_core::{
    CheckResult, Command, Decision, Event, FileKind, FileState, Lease, LeaseStatus,
    MAX_CHECK_NOTICES, MAX_CHECKS, MAX_KNOWN, MAX_LANDINGS, MAX_MESSAGES, MAX_NOTES,
    MAX_TURN_QUEUE, MAX_UNSETTLED, OWN_TERMINAL, ObservedFile, Outcome, Reservation,
    SnapshotRecord, SourceOrigin, State, ToolIdentity, TurnQueueing, apply, decide, expiry_events,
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
    RefusalNamesLiveHolder,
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
        if self.check == Check::RefusalNamesLiveHolder {
            self.live_holders(&command, &decision)?;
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

    /// Lightweight variant of `decide` for checks that do not replay `log` or
    /// issue `Step::Retry`: avoids cloning the whole `State` on every step.
    fn decide_fast(&mut self, command: Command) -> Result<(), TestCaseError> {
        self.next_id += 1;
        let id = format!("r{}", self.next_id);
        for event in expiry_events(&self.state, self.now_ms) {
            apply(&mut self.state, &event).map_err(|error| {
                TestCaseError::fail(format!(
                    "apply refused an expiry event: {}: {}: {event:?}",
                    error.code, error.message
                ))
            })?;
        }
        let decision = decide(&self.state, &command, &id, self.now_ms);
        for event in &decision.events {
            apply(&mut self.state, event).map_err(|error| {
                TestCaseError::fail(format!(
                    "apply refused a decided event: {}: {}: {event:?}",
                    error.code, error.message
                ))
            })?;
        }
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
        let leases = self.state.leases().clone();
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
                self.state.leases(),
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
                        called: Vec::new(),
                        exclusive_files: false,
                        revalidated_from: Vec::new(),
                        git_ignored: None,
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
                ttl_ms: None,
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
                let generation = self.state.generation() + 1;
                self.last = None;
                self.record(Event::Booted { generation })
            }
            Step::Retry => self.retry(),
        }
    }

    /// Property 4, at the current time.
    fn one_holder(&self) -> Result<(), TestCaseError> {
        let mut holders: BTreeMap<(&str, &str), Vec<(&str, bool)>> = BTreeMap::new();
        for lease in self.state.leases().values().filter(|lease| {
            lease.status == LeaseStatus::Active
                && lease.generation == self.state.generation()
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
                leases.iter().filter(|(_, tool)| !tool).count() <= 1,
                "{workspace}:{path} has multiple manual leases: {leases:?}"
            );
        }
        Ok(())
    }

    fn live_holders(&self, command: &Command, decision: &Decision) -> Result<(), TestCaseError> {
        let Outcome::Conflict { holders, .. } = &decision.outcome else {
            return Ok(());
        };
        let (asker, asked) = match command {
            Command::Admit {
                session_id, paths, ..
            }
            | Command::AdmitTool {
                session_id, paths, ..
            } => (session_id, paths),
            other => {
                return Err(TestCaseError::fail(format!(
                    "{other:?} refused as a conflict"
                )));
            }
        };
        prop_assert!(!holders.is_empty(), "a conflict names no holder");
        for holder in holders {
            let lease = self.state.leases().get(&holder.lease_id);
            let Some(lease) = lease else {
                return Err(TestCaseError::fail(format!("unknown holder {holder:?}")));
            };
            prop_assert!(
                lease.status == LeaseStatus::Active
                    && lease.generation == self.state.generation()
                    && lease.expires_at_ms > self.now_ms,
                "the refusal names a lease that is not live at {}: {lease:?}",
                self.now_ms
            );
            prop_assert_eq!(&holder.session_id, &lease.session_id);
            let manual = matches!(command, Command::Admit { .. });
            prop_assert!(
                &holder.session_id != asker || manual,
                "a tool call refused by its own session's lease {lease:?}"
            );
            prop_assert!(
                !holder.paths.is_empty()
                    && holder
                        .paths
                        .iter()
                        .all(|path| asked.contains(path) && lease.paths.contains(path)),
                "holder paths {:?} are not held by {} and asked for {asked:?}",
                holder.paths,
                lease.lease_id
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
            prop_assert_eq!(turn.generation, self.state.generation());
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
                prop_assert_eq!(waiter.generation, self.state.generation());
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
                .filter(|w| w.generation == self.state.generation())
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
            let Some(new) = self.state.leases().get(id) else {
                let is_over = old.status != LeaseStatus::Active;
                prop_assert!(is_over, "active lease {id} was removed");
                continue;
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
            self.state.generation() >= generation,
            "the generation went back from {generation} to {}",
            self.state.generation()
        );
        for lease in self.state.leases().values() {
            prop_assert!(
                lease.status != LeaseStatus::Active || lease.generation == self.state.generation(),
                "lease {} is active from generation {} in generation {}",
                lease.lease_id,
                lease.generation,
                self.state.generation()
            );
        }
        Ok(())
    }

    /// Property 6, once the expiry events due now are applied.
    fn none_due(&self) -> Result<(), TestCaseError> {
        let due: Vec<&str> = self
            .state
            .leases()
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
        let leases = self
            .state
            .leases()
            .values()
            .map(|lease| lease.expires_at_ms);
        let turns = self.state.turns().values().map(|turn| turn.expires_at_ms);
        self.now_ms = self.now_ms.max(leases.chain(turns).max().unwrap_or(0));
        for event in expiry_events(&self.state, self.now_ms) {
            self.record(event)?;
        }
        let held: Vec<&str> = self
            .state
            .leases()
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
        let (before, generation) = (run.state.leases().clone(), run.state.generation());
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

#[derive(Debug, Clone)]
enum Jump {
    Admit {
        session: usize,
        paths: u8,
        ttl_ms: u64,
    },
    Complete {
        session: usize,
        lease: usize,
    },
    Shift {
        ms: i64,
    },
    Edge {
        lease: usize,
        before: bool,
        session: usize,
        ttl_ms: u64,
    },
    Boot,
    Register {
        session: usize,
    },
}

fn jumps() -> impl Strategy<Value = Vec<Jump>> {
    let session = 0..3_usize;
    let jump = prop_oneof![
        4 => (session.clone(), 1_u8..(1 << PATHS.len()), 1_u64..=400)
            .prop_map(|(session, paths, ttl_ms)| Jump::Admit { session, paths, ttl_ms }),
        2 => (session.clone(), 0_usize..8)
            .prop_map(|(session, lease)| Jump::Complete { session, lease }),
        4 => (-300_i64..=300).prop_map(|ms| Jump::Shift { ms }),
        3 => (0_usize..8, any::<bool>(), session.clone(), 1_u64..=400).prop_map(
            |(lease, before, session, ttl_ms)| Jump::Edge { lease, before, session, ttl_ms }
        ),
        1 => Just(Jump::Boot),
        1 => session.prop_map(|session| Jump::Register { session }),
    ];
    prop::collection::vec(jump, 1..40)
}

struct Granted {
    lease_id: String,
    session: usize,
    paths: Vec<String>,
    granted_at_ms: u64,
    ttl_ms: u64,
    deadline_ms: u64,
    ended: bool,
}

struct Clock {
    run: Run,
    raw_ms: u64,
    monotonic_ms: u64,
    granted: Vec<Granted>,
    registered: [u64; 3],
}

impl Clock {
    fn new(start_ms: u64) -> Result<Self, TestCaseError> {
        let mut run = Run::new(Check::OneHolder)?;
        run.now_ms = start_ms;
        Ok(Self {
            run,
            raw_ms: start_ms,
            monotonic_ms: start_ms,
            granted: Vec::new(),
            registered: [1; 3],
        })
    }

    fn expire_elapsed(&mut self) {
        for lease in &mut self.granted {
            let elapsed = self.monotonic_ms.saturating_sub(lease.granted_at_ms);
            lease.ended |= elapsed >= lease.ttl_ms;
        }
    }

    fn shift(&mut self, ms: i64) {
        self.raw_ms = self.raw_ms.saturating_add_signed(ms);
        if ms > 0 {
            self.monotonic_ms = self.monotonic_ms.saturating_add(ms.unsigned_abs());
        }
        self.run.now_ms = self.monotonic_ms;
        self.expire_elapsed();
    }

    fn decide(&mut self, command: Command) -> Result<Decision, TestCaseError> {
        self.run.now_ms = self.monotonic_ms;
        self.expire_elapsed();
        self.run.decide(command)?;
        match &self.run.last {
            Some((.., decision)) => Ok(decision.clone()),
            None => Err(TestCaseError::fail("no decision was kept")),
        }
    }

    fn overlapping(&self, paths: &[String], own: Option<usize>) -> Vec<&str> {
        let mut ids: Vec<&str> = self
            .granted
            .iter()
            .filter(|lease| !lease.ended && own.is_none_or(|own| lease.session != own))
            .filter(|lease| lease.paths.iter().any(|path| paths.contains(path)))
            .map(|lease| lease.lease_id.as_str())
            .collect();
        ids.sort_unstable();
        ids
    }

    fn admit(
        &mut self,
        session: usize,
        paths: Vec<String>,
        ttl_ms: u64,
    ) -> Result<Decision, TestCaseError> {
        let now = self.monotonic_ms;
        let decision = self.decide(Command::Admit {
            session_id: SESSIONS[session].0.into(),
            paths: paths.clone(),
            ttl_ms,
        })?;
        let current = self.registered[session] == self.run.state.generation();
        let others: Vec<String> = self
            .overlapping(&paths, Some(session))
            .into_iter()
            .map(Into::into)
            .collect();
        let live: Vec<String> = self
            .overlapping(&paths, None)
            .into_iter()
            .map(Into::into)
            .collect();
        match &decision.outcome {
            Outcome::Admitted { lease } => {
                prop_assert!(
                    current,
                    "a session of an earlier generation was granted {lease:?}"
                );
                prop_assert!(
                    others.is_empty(),
                    "granted {lease:?} at {now} (raw {}) over live {others:?}",
                    self.raw_ms
                );
                prop_assert_eq!(lease.expires_at_ms, now + ttl_ms);
                self.granted.push(Granted {
                    lease_id: lease.lease_id.clone(),
                    session,
                    paths,
                    granted_at_ms: now,
                    ttl_ms,
                    deadline_ms: now + ttl_ms,
                    ended: false,
                });
            }
            Outcome::Conflict { holders, .. } => {
                let mut named: Vec<String> = holders
                    .iter()
                    .map(|holder| holder.lease_id.clone())
                    .collect();
                named.sort_unstable();
                named.dedup();
                prop_assert!(
                    !named.is_empty()
                        && others.iter().all(|id| named.contains(id))
                        && named.iter().all(|id| live.contains(id)),
                    "the refusal at {} (raw {}) names {:?}; live holders {:?}, of other sessions {:?}",
                    now,
                    self.raw_ms,
                    named,
                    live,
                    others
                );
            }
            other => prop_assert!(
                !current || live.len() > others.len(),
                "a current session with no live holder was refused at {now}: {other:?}"
            ),
        }
        Ok(decision)
    }

    fn step(&mut self, jump: &Jump) -> Result<(), TestCaseError> {
        let decided = match *jump {
            Jump::Admit {
                session,
                paths,
                ttl_ms,
            } => {
                self.admit(session, chosen(paths), ttl_ms)?;
                true
            }
            Jump::Complete { session, lease } => {
                if self.granted.is_empty() {
                    return Ok(());
                }
                let index = lease % self.granted.len();
                let decision = self.decide(Command::Complete {
                    session_id: SESSIONS[session].0.into(),
                    lease_id: self.granted[index].lease_id.clone(),
                })?;
                if let Outcome::Completed { lease_id } = &decision.outcome {
                    let lease = &mut self.granted[index];
                    prop_assert!(
                        !lease.ended && lease.session == session,
                        "{lease_id} was completed by {session} after it ended or by another session"
                    );
                    lease.ended = true;
                }
                true
            }
            Jump::Shift { ms } => {
                self.shift(ms);
                false
            }
            Jump::Edge {
                lease,
                before,
                session,
                ttl_ms,
            } => {
                if self.granted.is_empty() {
                    return Ok(());
                }
                let lease = &self.granted[lease % self.granted.len()];
                let paths = lease.paths.clone();
                let target = lease.deadline_ms - u64::from(before);
                if target >= self.monotonic_ms {
                    let delta = target - self.monotonic_ms;
                    self.monotonic_ms = target;
                    self.raw_ms = self.raw_ms.saturating_add(delta);
                    self.run.now_ms = self.monotonic_ms;
                    self.expire_elapsed();
                }
                self.admit(session, paths, ttl_ms)?;
                true
            }
            Jump::Boot => {
                self.run.step(&Step::Boot)?;
                for lease in &mut self.granted {
                    lease.ended = true;
                }
                true
            }
            Jump::Register { session } => {
                self.decide(register(session))?;
                self.registered[session] = self.run.state.generation();
                true
            }
        };
        self.run.one_holder()?;
        let generation = self.run.state.generation();
        let mut active: Vec<(&str, u64)> = self
            .run
            .state
            .leases()
            .values()
            .filter(|lease| {
                lease.status == LeaseStatus::Active
                    && lease.generation == generation
                    && (decided || lease.expires_at_ms > self.monotonic_ms)
            })
            .map(|lease| (lease.lease_id.as_str(), lease.expires_at_ms))
            .collect();
        active.sort_unstable();
        let mut live: Vec<(&str, u64)> = self
            .granted
            .iter()
            .filter(|lease| !lease.ended)
            .map(|lease| (lease.lease_id.as_str(), lease.deadline_ms))
            .collect();
        live.sort_unstable();
        prop_assert_eq!(
            active,
            live,
            "active leases differ from monotonic deadlines at {} (raw {})",
            self.monotonic_ms,
            self.raw_ms
        );
        Ok(())
    }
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
    fn every_refusal_names_a_live_holder_of_an_asked_path(steps in steps()) {
        run(Check::RefusalNamesLiveHolder, &steps)?;
    }

    #[test]
    fn leases_follow_their_deadlines_when_the_clock_jumps_either_way(jumps in jumps()) {
        let mut clock = Clock::new(1_000)?;
        for jump in &jumps {
            clock.step(jump)?;
        }
    }

    #[test]
    fn raw_backward_timestamps_preserve_safety_and_never_expire_or_revive_early(jumps in jumps()) {
        let mut run = Run::new(Check::OneHolder)?;
        let mut registered = [1_u64; 3];
        let mut ended_ids: Vec<String> = Vec::new();
        for jump in &jumps {
            match *jump {
                Jump::Admit {
                    session,
                    paths,
                    ttl_ms,
                } => {
                    let before_active: Vec<(String, u64)> = run
                        .state
                        .leases()
                        .values()
                        .filter(|lease| {
                            lease.status == LeaseStatus::Active
                                && lease.generation == run.state.generation()
                        })
                        .map(|lease| (lease.lease_id.clone(), lease.expires_at_ms))
                        .collect();
                    let now = run.now_ms;
                    let paths = chosen(paths);
                    run.decide(Command::Admit {
                        session_id: SESSIONS[session].0.into(),
                        paths,
                        ttl_ms,
                    })?;
                    let current = registered[session] == run.state.generation();
                    if let Some((.., decision)) = &run.last
                        && let Outcome::Admitted { lease } = &decision.outcome
                    {
                        prop_assert!(
                            current,
                            "a stale session was granted {lease:?} under raw clock {now}"
                        );
                    }
                    for (id, deadline) in before_active {
                        if now < deadline {
                            let lease = &run.state.leases()[&id];
                            prop_assert_eq!(
                                &lease.status,
                                &LeaseStatus::Active,
                                "lease {} expired early at {} before deadline {}",
                                id,
                                now,
                                deadline
                            );
                        }
                    }
                }
                Jump::Complete { session, lease } => {
                    if run.granted.is_empty() {
                        continue;
                    }
                    let id = run.granted[lease % run.granted.len()].clone();
                    run.decide(Command::Complete {
                        session_id: SESSIONS[session].0.into(),
                        lease_id: id,
                    })?;
                }
                Jump::Shift { ms } => {
                    run.now_ms = run.now_ms.saturating_add_signed(ms);
                }
                Jump::Edge {
                    lease,
                    before,
                    session,
                    ttl_ms,
                } => {
                    if run.granted.is_empty() {
                        continue;
                    }
                    let id = &run.granted[lease % run.granted.len()];
                    let Some(existing) = run.state.leases().get(id) else {
                        continue;
                    };
                    let (paths, deadline) = (existing.paths.clone(), existing.expires_at_ms);
                    run.now_ms = deadline.saturating_sub(u64::from(before));
                    run.decide(Command::Admit {
                        session_id: SESSIONS[session].0.into(),
                        paths,
                        ttl_ms,
                    })?;
                }
                Jump::Boot => run.step(&Step::Boot)?,
                Jump::Register { session } => {
                    run.decide(register(session))?;
                    registered[session] = run.state.generation();
                }
            }
            for id in &ended_ids {
                prop_assert!(
                    run.state
                        .leases()
                        .get(id)
                        .is_none_or(|lease| lease.status != LeaseStatus::Active),
                    "ended lease {} became active again at raw clock {}",
                    id,
                    run.now_ms
                );
            }
            for lease in run.state.leases().values() {
                if lease.status != LeaseStatus::Active && !ended_ids.contains(&lease.lease_id) {
                    ended_ids.push(lease.lease_id.clone());
                }
            }
            run.one_holder()?;
        }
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

#[test]
fn a_backward_jump_after_crossing_a_deadline_does_not_keep_the_lease_blocking() {
    let mut clock = Clock::new(100).unwrap();
    let first = clock.admit(0, vec!["src/a.rs".into()], 10).unwrap();
    let Outcome::Admitted { lease: first_lease } = first.outcome else {
        panic!("expected first lease to be admitted: {first:?}");
    };
    assert_eq!(first_lease.expires_at_ms, 110);
    clock.step(&Jump::Shift { ms: 11 }).unwrap();
    clock.step(&Jump::Shift { ms: -12 }).unwrap();
    assert_eq!(clock.raw_ms, 99);
    assert_eq!(clock.monotonic_ms, 111);
    let second = clock.admit(1, vec!["src/a.rs".into()], 10).unwrap();
    let Outcome::Admitted {
        lease: second_lease,
    } = second.outcome
    else {
        panic!("expected second session admitted after monotonic 111 crossed 110: {second:?}");
    };
    assert_eq!(second_lease.expires_at_ms, 121);
    assert_eq!(
        clock.run.state.leases()[&first_lease.lease_id].status,
        LeaseStatus::Expired
    );

    let mut backward = Clock::new(100).unwrap();
    let held = backward.admit(0, vec!["src/b.rs".into()], 10).unwrap();
    let Outcome::Admitted { lease: held_lease } = held.outcome else {
        panic!("expected initial lease to be admitted: {held:?}");
    };
    backward.step(&Jump::Shift { ms: -50 }).unwrap();
    assert_eq!(backward.raw_ms, 50);
    let blocked = backward.admit(1, vec!["src/b.rs".into()], 10).unwrap();
    assert!(matches!(blocked.outcome, Outcome::Conflict { .. }));
    backward.step(&Jump::Shift { ms: 9 }).unwrap();
    assert_eq!(backward.raw_ms, 59);
    let still_blocked = backward.admit(1, vec!["src/b.rs".into()], 10).unwrap();
    assert!(matches!(still_blocked.outcome, Outcome::Conflict { .. }));
    backward.step(&Jump::Shift { ms: 1 }).unwrap();
    assert_eq!(backward.raw_ms, 60);
    let after_ttl = backward.admit(1, vec!["src/b.rs".into()], 10).unwrap();
    let Outcome::Admitted { lease: next_lease } = after_ttl.outcome else {
        panic!("expected second session admitted at exact elapsed TTL: {after_ttl:?}");
    };
    assert_eq!(next_lease.expires_at_ms, 120);
    assert_eq!(
        backward.run.state.leases()[&held_lease.lease_id].status,
        LeaseStatus::Expired
    );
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
            assert_eq!(state.generation(), expected, "a boot from {from} to {to}");
            if to <= from {
                assert_eq!(state, before, "a refused boot from {from} to {to}");
            }
        }
    }
}

#[derive(Debug, Clone)]
enum BoundStep {
    SendMessage {
        workspace: usize,
        from: Option<usize>,
        to: Option<usize>,
    },
    AckMessage {
        session: usize,
        index: usize,
    },
    RetractMessage {
        workspace: usize,
        index: usize,
    },
    Remember {
        workspace: usize,
    },
    Forget {
        workspace: usize,
        index: usize,
    },
    RecordCheck {
        workspace: usize,
        promotion: bool,
    },
    RecordLanding {
        workspace: usize,
    },
    JoinTurnQueue {
        session: usize,
        onto: usize,
    },
    ReleaseTurn {
        workspace: usize,
        onto: usize,
    },
    RefuseWrite {
        session: usize,
    },
    SettleRefusals {
        session: usize,
    },
    ObserveSource {
        session: usize,
        start: usize,
        count: usize,
    },
    Advance {
        ms: u64,
    },
    Boot,
}

fn bound_step() -> impl Strategy<Value = BoundStep> {
    let ws = 0..WORKSPACES.len();
    let sess = 0..SESSIONS.len();
    prop_oneof![
        6 => (ws.clone(), prop::option::of(sess.clone()), prop::option::of(sess.clone()))
            .prop_map(|(workspace, from, to)| BoundStep::SendMessage { workspace, from, to }),
        2 => (sess.clone(), 0_usize..16)
            .prop_map(|(session, index)| BoundStep::AckMessage { session, index }),
        2 => (ws.clone(), 0_usize..16)
            .prop_map(|(workspace, index)| BoundStep::RetractMessage { workspace, index }),
        6 => ws.clone().prop_map(|workspace| BoundStep::Remember { workspace }),
        1 => (ws.clone(), 0_usize..16)
            .prop_map(|(workspace, index)| BoundStep::Forget { workspace, index }),
        6 => (ws.clone(), any::<bool>())
            .prop_map(|(workspace, promotion)| BoundStep::RecordCheck { workspace, promotion }),
        5 => ws.clone().prop_map(|workspace| BoundStep::RecordLanding { workspace }),
        4 => (sess.clone(), 0..ONTO.len())
            .prop_map(|(session, onto)| BoundStep::JoinTurnQueue { session, onto }),
        1 => (ws, 0..ONTO.len())
            .prop_map(|(workspace, onto)| BoundStep::ReleaseTurn { workspace, onto }),
        4 => (0_usize..3).prop_map(|session| BoundStep::RefuseWrite { session }),
        1 => sess.clone().prop_map(|session| BoundStep::SettleRefusals { session }),
        6 => (sess, 0_usize..192, 1_usize..=16)
            .prop_map(|(session, start, count)| BoundStep::ObserveSource { session, start, count }),
        2 => (1_u64..=200).prop_map(|ms| BoundStep::Advance { ms }),
        1 => Just(BoundStep::Boot),
    ]
}

fn bound_steps() -> impl Strategy<Value = Vec<BoundStep>> {
    prop::collection::vec(bound_step(), 80..180)
}

fn hex_oid(seed: u64) -> String {
    format!("{seed:040x}")
}

fn assert_kept_bounds(state: &State) -> Result<(), TestCaseError> {
    for (ws, list) in state.messages() {
        prop_assert!(
            list.len() <= MAX_MESSAGES,
            "workspace {ws} holds {} messages, above {MAX_MESSAGES}",
            list.len()
        );
    }
    for (ws, list) in state.dropped_messages() {
        prop_assert!(
            list.len() <= MAX_MESSAGES,
            "workspace {ws} holds {} dropped messages, above {MAX_MESSAGES}",
            list.len()
        );
    }
    for (session, list) in state.retracted_notices() {
        prop_assert!(
            list.len() <= MAX_MESSAGES,
            "session {session} holds {} retracted notices, above {MAX_MESSAGES}",
            list.len()
        );
    }
    for (ws, list) in state.notes() {
        prop_assert!(
            list.len() <= MAX_NOTES,
            "workspace {ws} holds {} notes, above {MAX_NOTES}",
            list.len()
        );
    }
    for (ws, list) in state.checks() {
        prop_assert!(
            list.len() <= MAX_CHECKS,
            "workspace {ws} holds {} checks, above {MAX_CHECKS}",
            list.len()
        );
    }
    for (ws, list) in state.landings() {
        prop_assert!(
            list.len() <= MAX_LANDINGS,
            "workspace {ws} holds {} landings, above {MAX_LANDINGS}",
            list.len()
        );
    }
    for (key, line) in state.turn_queues() {
        prop_assert!(
            line.len() <= MAX_TURN_QUEUE,
            "turn queue {key} holds {} waiters, above {MAX_TURN_QUEUE}",
            line.len()
        );
    }
    for (session, list) in state.unsettled() {
        prop_assert!(
            list.len() <= MAX_UNSETTLED,
            "session {session} holds {} unsettled refusals, above {MAX_UNSETTLED}",
            list.len()
        );
    }
    for (session, activity) in state.activity() {
        prop_assert!(
            activity.known.len() <= MAX_KNOWN,
            "session {session} holds {} known source versions, above {MAX_KNOWN}",
            activity.known.len()
        );
    }
    for (session, notices) in state.check_notices() {
        prop_assert!(
            notices.len() <= MAX_CHECK_NOTICES,
            "session {session} holds {} check notices, above {MAX_CHECK_NOTICES}",
            notices.len()
        );
    }
    Ok(())
}

fn record_check_command(workspace_id: &str, name: &str, oid: String) -> Command {
    Command::RecordCheck {
        workspace_id: workspace_id.into(),
        name: name.into(),
        command: "cargo test".into(),
        tree_oid: oid,
        head_oid: None,
        inputs: Vec::new(),
        result: CheckResult::Passed {},
        duration_ms: 10,
        report: None,
        tests: None,
        rerun: None,
        writes_before: None,
        command_id: None,
        symbol_findings: None,
    }
}

fn run_bound_step(run: &mut Run, step: &BoundStep) -> Result<(), TestCaseError> {
    match *step {
        BoundStep::SendMessage {
            workspace,
            from,
            to,
        } => {
            let ws = WORKSPACES[workspace].0;
            let from_id = from
                .filter(|&s| SESSIONS[s].1 == ws)
                .map(|s| SESSIONS[s].0.to_owned());
            let to_id = to
                .filter(|&s| SESSIONS[s].1 == ws)
                .map(|s| SESSIONS[s].0.to_owned());
            let n = run.next_id + 1;
            run.decide_fast(Command::SendMessage {
                workspace_id: ws.into(),
                from: from_id,
                to: to_id,
                text: format!("message {n}"),
                paths: Vec::new(),
                to_paths: Vec::new(),
                to_symbol: None,
                sender_source: None,
                now: false,
            })?;
        }
        BoundStep::AckMessage { session, index } => {
            let (session_id, ws) = SESSIONS[session];
            if let Some(id) = run
                .state
                .messages()
                .get(ws)
                .and_then(|list| list.get(index % list.len().max(1)))
                .map(|m| m.message_id.clone())
            {
                run.decide_fast(Command::AckMessage {
                    session_id: session_id.into(),
                    message_id: id,
                    pushed: false,
                })?;
            }
        }
        BoundStep::RetractMessage { workspace, index } => {
            let ws = WORKSPACES[workspace].0;
            if let Some(msg) = run
                .state
                .messages()
                .get(ws)
                .and_then(|list| list.get(index % list.len().max(1)))
                .cloned()
            {
                run.decide_fast(Command::RetractMessage {
                    workspace_id: ws.into(),
                    sender_source: msg.from.is_none().then(|| OWN_TERMINAL.into()),
                    from: msg.from,
                    message_id: Some(msg.message_id),
                })?;
            }
        }
        BoundStep::Remember { workspace } => {
            let ws = WORKSPACES[workspace].0;
            let n = run.next_id + 1;
            run.decide_fast(Command::Remember {
                workspace_id: ws.into(),
                author: None,
                text: format!("note {n}"),
                paths: vec!["src/a.rs".into()],
                symbol: None,
                tags: Vec::new(),
            })?;
        }
        BoundStep::Forget { workspace, index } => {
            let ws = WORKSPACES[workspace].0;
            if let Some(id) = run
                .state
                .notes()
                .get(ws)
                .and_then(|list| list.get(index % list.len().max(1)))
                .map(|note| note.note_id.clone())
            {
                run.decide_fast(Command::Forget {
                    workspace_id: ws.into(),
                    note_id: id,
                })?;
            }
        }
        BoundStep::RecordCheck {
            workspace,
            promotion,
        } => {
            let ws = WORKSPACES[workspace].0;
            let n = run.next_id + 1;
            let name = if promotion { "promotion" } else { "test" };
            run.decide_fast(record_check_command(ws, name, hex_oid(n)))?;
        }
        BoundStep::RecordLanding { workspace } => {
            let ws = WORKSPACES[workspace].0;
            let evidence = run.state.checks().get(ws).and_then(|records| {
                records
                    .iter()
                    .find(|record| record.result == (CheckResult::Passed {}))
                    .map(|record| (record.check_id.clone(), record.tree_oid.clone()))
            });
            let (check_id, tree_oid) = match evidence {
                Some(found) => found,
                None => {
                    let oid = hex_oid(run.next_id + 1);
                    run.decide_fast(record_check_command(ws, "test", oid.clone()))?;
                    let id = run.state.checks()[ws][0].check_id.clone();
                    (id, oid)
                }
            };
            let commit_oid = hex_oid(run.next_id + 10_000);
            run.decide_fast(Command::RecordLanding {
                workspace_id: ws.into(),
                onto: "trunk".into(),
                commit_oid,
                tree_oid,
                inputs: Vec::new(),
                check_id,
                rebased: Vec::new(),
                adapted: Vec::new(),
            })?;
        }
        BoundStep::JoinTurnQueue { session, onto } => {
            let (session_id, ws) = SESSIONS[session];
            let ticket = format!("t{}", run.next_id + 1);
            run.decide_fast(Command::TakeTurn {
                workspace_id: ws.into(),
                onto: ONTO[onto].into(),
                session_id: Some(session_id.into()),
                ttl_ms: 500,
                turn_id: None,
                queue: Some(TurnQueueing {
                    ticket,
                    wait_ms: 500,
                    joined: false,
                }),
            })?;
        }
        BoundStep::ReleaseTurn { workspace, onto } => {
            let ws = WORKSPACES[workspace].0;
            if let Some(turn_id) = run.held(ws, ONTO[onto]) {
                run.decide_fast(Command::ReleaseTurn {
                    workspace_id: ws.into(),
                    onto: ONTO[onto].into(),
                    turn_id,
                    attempts: Vec::new(),
                })?;
            }
        }
        BoundStep::RefuseWrite { session } => {
            let holder = (session + 1) % 3;
            run.decide_fast(Command::Admit {
                session_id: SESSIONS[holder].0.into(),
                paths: vec!["src/a.rs".into()],
                ttl_ms: 500,
            })?;
            let n = run.next_id + 1;
            run.decide_fast(Command::AdmitTool {
                session_id: SESSIONS[session].0.into(),
                paths: vec!["src/a.rs".into()],
                ttl_ms: 500,
                operation: ToolIdentity {
                    operation_id: format!("refuse-op-{n}"),
                    source: "test".into(),
                    tool: "Edit".into(),
                    input_digest: "b".repeat(64),
                },
                base: Vec::new(),
                regions: Vec::new(),
                overwrites: Vec::new(),
                whole_file: Vec::new(),
                called: Vec::new(),
                exclusive_files: false,
                revalidated_from: Vec::new(),
                git_ignored: None,
            })?;
        }
        BoundStep::SettleRefusals { session } => {
            run.decide_fast(Command::SessionStop {
                session_id: SESSIONS[session].0.into(),
                failure: None,
                prompt_id: None,
            })?;
        }
        BoundStep::ObserveSource {
            session,
            start,
            count,
        } => {
            let files: Vec<ObservedFile> = (0..count)
                .map(|offset| {
                    let index = (start + offset) % 192;
                    ObservedFile {
                        path: format!("src/f{index:03}.rs"),
                        state: FileState::Present {
                            digest: format!("{:064x}", index + 1),
                            kind: FileKind::Regular,
                        },
                    }
                })
                .collect();
            run.decide_fast(Command::ObserveSource {
                session_id: SESSIONS[session].0.into(),
                files,
                origin: SourceOrigin::Read,
            })?;
        }
        BoundStep::Advance { ms } => {
            run.now_ms += ms;
        }
        BoundStep::Boot => {
            let generation = run.state.generation() + 1;
            apply(&mut run.state, &Event::Booted { generation }).map_err(|error| {
                TestCaseError::fail(format!(
                    "apply refused Booted: {}: {}",
                    error.code, error.message
                ))
            })?;
            for session in 0..SESSIONS.len() {
                run.decide_fast(register(session))?;
            }
        }
    }
    Ok(())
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
    fn kept_lists_stay_within_their_bounds(steps in bound_steps()) {
        let mut run = Run::new(Check::ApplyAccepts)?;
        assert_kept_bounds(&run.state)?;
        for step in &steps {
            run_bound_step(&mut run, step)?;
            assert_kept_bounds(&run.state)?;
        }
    }
}

/// Property 13 (C11) deterministic overflow check: every kept list is driven
/// past its cap, reaches its exact bound, and never exceeds it.
#[test]
fn kept_lists_cap_at_exact_limits_when_overflowed() {
    let mut run = Run::new(Check::ApplyAccepts).expect("run starts");

    for _ in 0..(MAX_MESSAGES + 16) {
        run_bound_step(
            &mut run,
            &BoundStep::SendMessage {
                workspace: 0,
                from: Some(0),
                to: None,
            },
        )
        .expect("send message");
        assert_kept_bounds(&run.state).expect("bounds hold");
    }
    assert_eq!(run.state.messages()["w1"].len(), MAX_MESSAGES);

    for _ in 0..(MAX_NOTES + 16) {
        run_bound_step(&mut run, &BoundStep::Remember { workspace: 0 }).expect("remember");
        assert_kept_bounds(&run.state).expect("bounds hold");
    }
    assert_eq!(run.state.notes()["w1"].len(), MAX_NOTES);

    run_bound_step(
        &mut run,
        &BoundStep::RecordCheck {
            workspace: 0,
            promotion: true,
        },
    )
    .expect("promotion check");
    for _ in 0..(MAX_CHECKS + 16) {
        run_bound_step(
            &mut run,
            &BoundStep::RecordCheck {
                workspace: 0,
                promotion: false,
            },
        )
        .expect("ordinary check");
        assert_kept_bounds(&run.state).expect("bounds hold");
    }
    assert_eq!(run.state.checks()["w1"].len(), MAX_CHECKS);
    assert!(
        run.state.checks()["w1"]
            .iter()
            .any(|check| check.name == "promotion"),
        "promotion check stays kept within MAX_CHECKS"
    );

    for _ in 0..(MAX_LANDINGS + 16) {
        run_bound_step(&mut run, &BoundStep::RecordLanding { workspace: 0 }).expect("landing");
        assert_kept_bounds(&run.state).expect("bounds hold");
    }
    assert_eq!(run.state.landings()["w1"].len(), MAX_LANDINGS);

    for _ in 0..(MAX_TURN_QUEUE + 5) {
        run_bound_step(
            &mut run,
            &BoundStep::JoinTurnQueue {
                session: 0,
                onto: 0,
            },
        )
        .expect("turn queue");
        assert_kept_bounds(&run.state).expect("bounds hold");
    }
    let waiters: usize = run
        .state
        .turn_queues()
        .values()
        .map(Vec::len)
        .max()
        .unwrap_or(0);
    assert_eq!(waiters, MAX_TURN_QUEUE);

    for _ in 0..(MAX_UNSETTLED + 8) {
        run_bound_step(&mut run, &BoundStep::RefuseWrite { session: 0 }).expect("refuse write");
        assert_kept_bounds(&run.state).expect("bounds hold");
    }
    assert_eq!(run.state.unsettled()["s0"].len(), MAX_UNSETTLED);

    for chunk in 0..10 {
        run_bound_step(
            &mut run,
            &BoundStep::ObserveSource {
                session: 0,
                start: chunk * 16,
                count: 16,
            },
        )
        .expect("observe source");
        assert_kept_bounds(&run.state).expect("bounds hold");
    }
    assert_eq!(run.state.activity()["s0"].known.len(), MAX_KNOWN);
}
