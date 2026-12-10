// The landing push turn under stateright; see README.md beside this file.

use langspan_core::{
    Command, MAX_LANDING_ATTEMPTS, MAX_TURN_WAIT_MS, Outcome, State, TurnQueueing, apply, decide,
    expiry_events,
};
use stateright::{Checker, Model, Property};
use std::hash::{Hash, Hasher};
use std::time::Instant;

const WS: &str = "main";
const ONTO: &str = "trunk";
const T0: u64 = 1_000_000;
const TICK_MS: u64 = 5_000;
const TTL_MS: u64 = 10_000;
const OWNER_RUNS: u8 = 3;
const ATTEMPTS: u8 = MAX_LANDING_ATTEMPTS as u8;

const ONE_WRITE: &str = "one write per remote generation";
const LANDED_ON_REMOTE: &str = "landed only with the candidate on the remote";
const ONE_HOLDER: &str = "a lander with a live keeper holds the core's turn";
const KEPT_FOR_RECOVERY: &str = "a timed-out write keeps its pending write";
const DEFINITE: &str = "every landing without a timed-out write lands";
const RECOVERED: &str = "recover_push decides a timed-out write";
const SAFETY: [&str; 4] = [ONE_WRITE, LANDED_ON_REMOTE, ONE_HOLDER, KEPT_FOR_RECOVERY];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Writer {
    Lander(usize),
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum End {
    Landed { base: usize },
    PushUnknown,
    GaveUp,
    Failed,
    NothingToLand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Recover,
    Join,
    Waiting,
    Start,
    Push,
    Write,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Lander {
    phase: Phase,
    run: u8,
    attempt: u8,
    keeper: bool,
    built: Option<usize>,
    pending: Option<usize>,
    end: Option<End>,
    unknown_write: bool,
    timed_out: bool,
}

impl Lander {
    fn holding(&self) -> bool {
        matches!(self.phase, Phase::Start | Phase::Push | Phase::Write)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Action {
    Recover(usize),
    Join(usize),
    Poll(usize),
    RenewStart(usize),
    RenewPush(usize),
    Write(usize),
    WriteTimeout(usize, bool),
    KeeperExit(usize),
    OutsideWrite,
    Tick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct World {
    core: State,
    ticks: u8,
    remote: Vec<Writer>,
    writes: Vec<(Writer, usize)>,
    landers: Vec<Lander>,
    keeper_exits: u8,
    outside_writes: u8,
    faults: u8,
    recovered_after_fault: bool,
}

impl Hash for World {
    fn hash<H: Hasher>(&self, state: &mut H) {
        serde_json::to_string(&self.core).unwrap().hash(state);
        (self.ticks, &self.remote, &self.writes, &self.landers).hash(state);
        (self.keeper_exits, self.outside_writes, self.faults).hash(state);
        self.recovered_after_fault.hash(state);
    }
}

fn queue_command() -> Command {
    Command::TurnQueue {
        workspace_id: WS.into(),
        onto: ONTO.into(),
    }
}

fn name(i: usize) -> char {
    (b'A' + i as u8) as char
}

impl World {
    fn now(&self) -> u64 {
        T0 + u64::from(self.ticks) * TICK_MS
    }

    fn ticket(&self, i: usize) -> String {
        format!("l{i}-r{}", self.landers[i].run)
    }

    fn run(&mut self, command: Command) -> Outcome {
        let decision = decide(&self.core, &command, "m-request", self.now());
        for event in &decision.events {
            apply(&mut self.core, event).unwrap();
        }
        decision.outcome
    }

    fn take(&mut self, i: usize, queue: Option<bool>) -> Outcome {
        let ticket = self.ticket(i);
        self.run(Command::TakeTurn {
            workspace_id: WS.into(),
            onto: ONTO.into(),
            session_id: None,
            ttl_ms: TTL_MS,
            turn_id: queue.is_none().then(|| ticket.clone()),
            queue: queue.map(|joined| TurnQueueing {
                ticket,
                wait_ms: MAX_TURN_WAIT_MS,
                joined,
            }),
        })
    }

    fn renew(&mut self, i: usize) -> bool {
        match self.take(i, None) {
            Outcome::Turn { .. } => true,
            Outcome::Error { code, .. } if code == "turn_lost" => false,
            other => panic!("renewal answered {other:?}"),
        }
    }

    fn queue(&mut self, i: usize, joined: bool) -> bool {
        match self.take(i, Some(joined)) {
            Outcome::Turn { .. } => {
                let lander = &mut self.landers[i];
                (lander.phase, lander.attempt, lander.keeper) = (Phase::Start, 1, true);
                true
            }
            Outcome::TurnWaiting { .. } => false,
            other => panic!("queueing answered {other:?}"),
        }
    }

    fn release(&mut self, i: usize) {
        let turn_id = self.ticket(i);
        let released = self.run(Command::ReleaseTurn {
            workspace_id: WS.into(),
            onto: ONTO.into(),
            turn_id,
            attempts: Vec::new(),
        });
        assert!(matches!(released, Outcome::TurnReleased { .. }));
        let lander = &mut self.landers[i];
        (lander.keeper, lander.built) = (false, None);
    }

    fn end(&mut self, i: usize, end: End) {
        let lander = &mut self.landers[i];
        (lander.end, lander.phase) = (Some(end), Phase::Done);
    }

    fn finish(&mut self, i: usize, end: End) {
        self.release(i);
        self.end(i, end);
    }

    fn recover_push(&mut self, i: usize) -> Option<&'static str> {
        let base = self.landers[i].pending?;
        if self.landers[i].unknown_write {
            self.landers[i].unknown_write = false;
            self.recovered_after_fault = true;
        }
        if self.remote.get(base) == Some(&Writer::Lander(i)) {
            self.end(i, End::Landed { base });
            Some("landed: the candidate is on the remote")
        } else if self.remote.len() == base {
            None
        } else {
            self.end(i, End::PushUnknown);
            Some("push_unknown: the remote is neither the candidate nor the saved base")
        }
    }

    fn lose(&mut self, i: usize) -> String {
        self.release(i);
        let lander = &mut self.landers[i];
        if lander.run < OWNER_RUNS {
            (lander.run, lander.phase, lander.attempt) = (lander.run + 1, Phase::Recover, 0);
            return "the owner exits (Transient) and the supervisor runs it again".into();
        }
        if let Some(why) = self.recover_push(i) {
            return format!("the last owner run fails; recover_push: {why}");
        }
        let holder = match self.run(queue_command()) {
            Outcome::TurnQueue { holder, .. } => holder.is_some(),
            other => panic!("the queue answered {other:?}"),
        };
        let end = if self.landers[i].pending.is_some() && holder {
            End::PushUnknown
        } else {
            End::Failed
        };
        self.end(i, end);
        format!("the last owner run fails: {end:?}")
    }
}

#[derive(Clone)]
struct Landing {
    landers: usize,
    ticks: u8,
    keeper_exits: u8,
    outside_writes: u8,
    faults: u8,
    before_fix: bool,
}

impl Landing {
    fn clears_pending(&self, definitive: bool) -> bool {
        !self.before_fix && definitive
    }

    fn step(&self, last: &World, action: Action) -> Option<(World, String)> {
        let mut w = last.clone();
        let note = match action {
            Action::Recover(i) => {
                let pending = w.landers[i].pending.is_some();
                match w.recover_push(i) {
                    Some(why) => format!("recover_push: {why}"),
                    None => {
                        w.landers[i].phase = Phase::Join;
                        let why = if pending {
                            "the remote is at the saved base"
                        } else {
                            "no pending write"
                        };
                        format!("run {}: recover_push: {why}; land", w.landers[i].run)
                    }
                }
            }
            Action::Join(i) if w.queue(i, false) => "takes the turn".into(),
            Action::Join(i) => {
                w.landers[i].phase = Phase::Waiting;
                "waits in line".into()
            }
            Action::Poll(i) => {
                if !w.queue(i, true) {
                    return None;
                }
                "is granted the turn".into()
            }
            Action::RenewStart(i) => {
                let attempt = w.landers[i].attempt;
                if !w.renew(i) {
                    let then = w.lose(i);
                    format!("renew {attempt}-start: turn_lost; {then}")
                } else if w.remote.contains(&Writer::Lander(i)) {
                    w.finish(i, End::NothingToLand);
                    "renew, fetch: nothing to land".into()
                } else {
                    let tip = w.remote.len();
                    (w.landers[i].built, w.landers[i].phase) = (Some(tip), Phase::Push);
                    format!("renew {attempt}-start, fetch tip g{tip}, merge and gate")
                }
            }
            Action::RenewPush(i) => {
                let attempt = w.landers[i].attempt;
                if !w.renew(i) {
                    let then = w.lose(i);
                    format!("renew {attempt}-push: turn_lost; {then}")
                } else {
                    let lander = &mut w.landers[i];
                    (lander.pending, lander.phase) = (lander.built, Phase::Write);
                    format!("renew {attempt}-push, record the pending write")
                }
            }
            Action::Write(i) => {
                let base = w.landers[i].built?;
                if w.remote.len() == base {
                    w.remote.push(Writer::Lander(i));
                    w.writes.push((Writer::Lander(i), base));
                    w.finish(i, End::Landed { base });
                    format!("write on g{base} accepted: landed")
                } else {
                    if self.clears_pending(true) {
                        w.landers[i].pending = None;
                    }
                    w.landers[i].attempt += 1;
                    if w.landers[i].attempt > ATTEMPTS {
                        w.finish(i, End::GaveUp);
                    } else {
                        w.landers[i].phase = Phase::Start;
                    }
                    format!("write on g{base} rejected (non-fast-forward): Moved")
                }
            }
            Action::WriteTimeout(i, applied) => {
                let base = w.landers[i].built?;
                w.faults += 1;
                w.landers[i].timed_out = true;
                if applied {
                    w.remote.push(Writer::Lander(i));
                    w.writes.push((Writer::Lander(i), base));
                    w.finish(i, End::Landed { base });
                    "write timed out; the remote shows the candidate: landed".into()
                } else if w.remote.len() == base {
                    if self.clears_pending(false) {
                        w.landers[i].pending = None;
                    }
                    w.landers[i].unknown_write = true;
                    let then = w.lose(i);
                    format!("write timed out; the remote is still at the base: NotPushed; {then}")
                } else {
                    w.finish(i, End::PushUnknown);
                    "write timed out; the remote moved: push_unknown".into()
                }
            }
            Action::KeeperExit(i) => {
                w.keeper_exits += 1;
                w.landers[i].keeper = false;
                "its keeper stops renewing".into()
            }
            Action::OutsideWrite => {
                w.outside_writes += 1;
                w.writes.push((Writer::Outside, w.remote.len()));
                w.remote.push(Writer::Outside);
                return Some((w, "an outside writer advances the remote".into()));
            }
            Action::Tick => {
                for i in 0..w.landers.len() {
                    if w.landers[i].holding() && w.landers[i].keeper && !w.renew(i) {
                        w.landers[i].keeper = false;
                    }
                }
                w.ticks += 1;
                for event in expiry_events(&w.core, w.now()) {
                    apply(&mut w.core, &event).unwrap();
                }
                for i in 0..w.landers.len() {
                    if w.landers[i].phase == Phase::Waiting {
                        w.queue(i, true);
                    }
                }
                return Some((w, format!("time passes to tick {}", last.ticks + 1)));
            }
        };
        Some((w, note))
    }
}

impl Model for Landing {
    type State = World;
    type Action = Action;

    fn init_states(&self) -> Vec<World> {
        let mut core = State::default();
        apply(&mut core, &langspan_core::Event::Booted { generation: 1 }).unwrap();
        let lander = Lander {
            phase: Phase::Recover,
            run: 1,
            attempt: 0,
            keeper: false,
            built: None,
            pending: None,
            end: None,
            unknown_write: false,
            timed_out: false,
        };
        let mut world = World {
            core,
            ticks: 0,
            remote: Vec::new(),
            writes: Vec::new(),
            landers: vec![lander; self.landers],
            keeper_exits: 0,
            outside_writes: 0,
            faults: 0,
            recovered_after_fault: false,
        };
        world.run(Command::WorkspaceRegister {
            workspace_id: WS.into(),
            root: "/repos/main".into(),
        });
        vec![world]
    }

    fn actions(&self, w: &World, actions: &mut Vec<Action>) {
        for (i, lander) in w.landers.iter().enumerate() {
            actions.push(match lander.phase {
                Phase::Recover => Action::Recover(i),
                Phase::Join => Action::Join(i),
                Phase::Waiting => Action::Poll(i),
                Phase::Start => Action::RenewStart(i),
                Phase::Push => Action::RenewPush(i),
                Phase::Write => Action::Write(i),
                Phase::Done => continue,
            });
            if lander.phase == Phase::Write && w.faults < self.faults {
                if lander.built == Some(w.remote.len()) {
                    actions.push(Action::WriteTimeout(i, true));
                }
                actions.push(Action::WriteTimeout(i, false));
            }
            if lander.holding() && lander.keeper && w.keeper_exits < self.keeper_exits {
                actions.push(Action::KeeperExit(i));
            }
        }
        let open = w.landers.iter().any(|l| l.phase != Phase::Done);
        if open && w.outside_writes < self.outside_writes {
            actions.push(Action::OutsideWrite);
        }
        if open && w.ticks < self.ticks {
            actions.push(Action::Tick);
        }
    }

    fn next_state(&self, last: &World, action: Action) -> Option<World> {
        self.step(last, action).map(|(world, _)| world)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(ONE_WRITE, |_, w: &World| {
                let mut bases: Vec<usize> = w.writes.iter().map(|(_, base)| *base).collect();
                bases.sort_unstable();
                bases.windows(2).all(|pair| pair[0] != pair[1])
            }),
            Property::always(LANDED_ON_REMOTE, |_, w: &World| {
                w.landers.iter().enumerate().all(|(i, l)| match l.end {
                    Some(End::Landed { base }) => w.remote.get(base) == Some(&Writer::Lander(i)),
                    _ => true,
                })
            }),
            Property::always(ONE_HOLDER, |_, w: &World| {
                let decision = decide(&w.core, &queue_command(), "m-check", w.now());
                let Outcome::TurnQueue { holder, .. } = decision.outcome else {
                    panic!("the queue answered {:?}", decision.outcome);
                };
                let holder = holder.map(|turn| turn.turn_id);
                (0..w.landers.len())
                    .filter(|i| w.landers[*i].holding() && w.landers[*i].keeper)
                    .all(|i| holder.as_deref() == Some(w.ticket(i).as_str()))
            }),
            Property::always(KEPT_FOR_RECOVERY, |_, w: &World| {
                w.landers
                    .iter()
                    .all(|l| !l.unknown_write || l.pending.is_some())
            }),
            Property::eventually(DEFINITE, |_, w: &World| {
                w.landers
                    .iter()
                    .all(|l| l.timed_out || matches!(l.end, Some(End::Landed { .. })))
            }),
            Property::sometimes(RECOVERED, |_, w: &World| w.recovered_after_fault),
        ]
    }
}

struct Run<C> {
    checker: C,
}

fn check(model: Landing) -> Run<impl Checker<Landing>> {
    let started = Instant::now();
    let checker = model.checker().spawn_bfs().join();
    eprintln!(
        "{} states, {} distinct, max depth {}, in {:?}",
        checker.state_count(),
        checker.unique_state_count(),
        checker.max_depth(),
        started.elapsed()
    );
    Run { checker }
}

impl<C: Checker<Landing>> Run<C> {
    fn trace(&self, property: &'static str) -> Option<Vec<(Action, String)>> {
        let path = self.checker.discovery(property)?;
        let model = self.checker.model();
        let mut world = model.init_states().remove(0);
        let mut notes = Vec::new();
        for action in path.into_actions() {
            let (next, note) = model.step(&world, action).unwrap();
            let who = match action {
                Action::Tick | Action::OutsideWrite => "-".into(),
                Action::Recover(i)
                | Action::Join(i)
                | Action::Poll(i)
                | Action::RenewStart(i)
                | Action::RenewPush(i)
                | Action::Write(i)
                | Action::WriteTimeout(i, _)
                | Action::KeeperExit(i) => name(i).to_string(),
            };
            eprintln!("  {who}: {note}");
            notes.push((action, format!("{who}: {note}")));
            world = next;
        }
        Some(notes)
    }

    fn assert_safe(&self) {
        let distinct = self.checker.unique_state_count();
        assert!(distinct > 1_000, "only {distinct} distinct states");
        for property in SAFETY {
            if self.trace(property).is_some() {
                panic!("{property} fails in the trace above");
            }
        }
    }
}

fn landers() -> usize {
    match std::env::var("LANGSPAN_MODEL_LANDERS").as_deref() {
        Err(_) => 2,
        Ok(text) => match text.parse() {
            Ok(n @ 2..=4) => n,
            _ => panic!("LANGSPAN_MODEL_LANDERS must be 2 to 4, got {text:?}"),
        },
    }
}

fn model() -> Landing {
    let landers = landers();
    Landing {
        landers,
        ticks: 2 + landers as u8 / 2,
        keeper_exits: 1,
        outside_writes: 1,
        faults: 1,
        before_fix: false,
    }
}

#[test]
fn before_the_fix_a_refused_landing_whose_turn_is_lost_ends_push_unknown_issue_1385() {
    let run = check(Landing {
        outside_writes: 0,
        faults: 0,
        before_fix: true,
        ..model()
    });
    run.assert_safe();
    let trace = run
        .trace(DEFINITE)
        .expect("the checker finds #1385: a landing with no timed-out write that does not land");
    let at = |want: &dyn Fn(&str) -> bool| trace.iter().position(|(_, note)| want(note));
    let moved = at(&|n| n.contains("rejected (non-fast-forward): Moved")).expect("a Moved write");
    let who = &trace[moved].1[..1];
    let lost = at(&|n| n.starts_with(who) && n.contains(": turn_lost")).expect("lost");
    let unknown = at(&|n| n.starts_with(who) && n.contains("recover_push: push_unknown"));
    let landed = at(&|n| !n.starts_with(who) && n.contains("accepted: landed"));
    assert!(
        landed.is_some_and(|landed| landed < moved),
        "another landing lands first"
    );
    assert!(
        moved < lost && Some(lost) < unknown,
        "Moved, then turn_lost, then push_unknown"
    );
}

#[test]
fn clearing_the_pending_write_on_a_definite_rejection_ends_every_landing() {
    let run = check(model());
    run.assert_safe();
    if let Some(trace) = run.trace(DEFINITE) {
        panic!("a landing without a timed-out write does not land: {trace:?}");
    }
    assert!(
        run.trace(RECOVERED).is_some(),
        "a timed-out write is still settled by recover_push"
    );
}
