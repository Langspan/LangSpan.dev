use langspan_core::{
    Command, Event, Outcome, SessionId, State, SwarmReservation, SwarmStep, TaskAction, TaskState,
    apply, decide, expiry_events,
};
use stateright::{Checker, Model, Property};
use std::hash::{Hash, Hasher};
use std::time::Instant;

const SWARM: &str = "s";
const WS: &str = "w";
const T0: u64 = 1_000_000;
const TICK_MS: u64 = 5_000;
const TTL_MS: u64 = 60_000;
const MAX_EPOCH: u64 = 2;
const MAX_DEPTH: usize = 9;
const NAMES: [&str; 3] = ["lead", "w0", "w1"];
const PANES: [&str; 3] = ["%1", "%2", "%3"];
const HOME: [&str; 3] = ["claude-code.lead", "claude-code.w0", "claude-code.w1"];
const NEXT: [&str; 2] = ["claude-code.w0b", "claude-code.w1b"];
const OPS: [TaskAction; 6] = [
    TaskAction::Claim,
    TaskAction::Block,
    TaskAction::Verify,
    TaskAction::Done,
    TaskAction::Release,
    TaskAction::Reopen,
];

const ONE_HOLDER: &str = "one holder";
const LATE_FAIR: &str = "late results are fair";
const REBIND_SAME: &str = "rebind is invisible";
const ONE_DONE: &str = "one completion per reopen";
const REPLAY: &str = "replay keeps the ledger and claim history";
const BOOT_SAME: &str = "a restart keeps the ledger and claim history";
const CLAIM_GRANTS: &str = "a claim grants nothing else";
const LATE_LANDED: &str = "late verify after take-back and rebind";
const CONTESTED: &str = "competing claim during rebind names the current claimer";
const HELD: &str = "late verify while a rebound worker holds the task names it";
const DONE_ONCE: &str = "a task reaches done";
const ALWAYS: [&str; 7] = [
    ONE_HOLDER,
    LATE_FAIR,
    REBIND_SAME,
    ONE_DONE,
    REPLAY,
    BOOT_SAME,
    CLAIM_GRANTS,
];
const WITNESS: [&str; 4] = [LATE_LANDED, CONTESTED, HELD, DONE_ONCE];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Fact {
    fresh: u8,
    fresh_old: u8,
    stale: u8,
    last: Option<u8>,
    last_old: bool,
    dones: u8,
    epoch: u8,
}

fn bit(actor: u8) -> u8 {
    1 << actor
}

#[derive(Clone, Debug)]
struct Snap {
    state: TaskState,
    owner: Option<String>,
}

struct Feed<'a, H>(&'a mut H);

impl<H: Hasher> std::io::Write for Feed<'_, H> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn feed<H: Hasher>(state: &State, hasher: &mut H) {
    serde_json::to_writer(Feed(hasher), state).unwrap();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Add,
    Update(u8, u8, u8),
    Rebind(u8),
    Boot,
    Tick,
}

#[derive(Clone, Debug)]
struct World {
    core: State,
    bare: State,
    shadow: Option<State>,
    log: Vec<Event>,
    ticks: u8,
    replaced: [bool; 2],
    facts: [Fact; 2],
    fair: bool,
    rebind_same: bool,
    task_only: bool,
    boot_same: bool,
    late_landed: bool,
    contested: bool,
    held: bool,
}

impl PartialEq for World {
    fn eq(&self, other: &Self) -> bool {
        self.core == other.core
            && self.bare == other.bare
            && self.shadow == other.shadow
            && self.held == other.held
            && self.ticks == other.ticks
            && self.replaced == other.replaced
            && self.facts == other.facts
            && self.fair == other.fair
            && self.rebind_same == other.rebind_same
            && self.task_only == other.task_only
            && self.boot_same == other.boot_same
            && self.late_landed == other.late_landed
            && self.contested == other.contested
    }
}

impl Eq for World {}

impl Hash for World {
    fn hash<H: Hasher>(&self, state: &mut H) {
        feed(&self.core, state);
        feed(&self.bare, state);
        self.shadow.is_some().hash(state);
        if let Some(shadow) = &self.shadow {
            feed(shadow, state);
        }
        self.held.hash(state);
        self.ticks.hash(state);
        self.replaced.hash(state);
        self.facts.hash(state);
        self.fair.hash(state);
        self.rebind_same.hash(state);
        self.task_only.hash(state);
        self.boot_same.hash(state);
        self.late_landed.hash(state);
        self.contested.hash(state);
    }
}

fn task_event(event: &Event) -> bool {
    matches!(event, Event::TaskAdded { .. } | Event::TaskChanged { .. })
}

fn drive(state: &mut State, command: &Command, now: u64) -> DecisionOut {
    let decision = decide(state, command, "model", now);
    for event in &decision.events {
        apply(state, event).expect("init event applies");
    }
    DecisionOut {
        events: decision.events,
        outcome: decision.outcome,
    }
}

struct DecisionOut {
    events: Vec<Event>,
    outcome: Outcome,
}

fn must(state: &mut State, command: Command) {
    let decision = drive(state, &command, T0);
    if matches!(decision.outcome, Outcome::Error { .. }) {
        panic!("setup refused {command:?}: {:?}", decision.outcome);
    }
}

fn register(id: &str) -> Command {
    Command::SessionRegister {
        session_id: id.to_owned(),
        workspace_id: WS.to_owned(),
        parent: None,
        headless: false,
    }
}

fn update_cmd(session: &str, task: u8, op: u8) -> Command {
    let action = OPS[op as usize];
    Command::TaskUpdate {
        session_id: session.to_owned(),
        task_id: format!("t{}", task + 1),
        action,
        evidence: (action == TaskAction::Verify).then(|| "passed".to_owned()),
        reason: (action == TaskAction::Block).then(|| "waiting".to_owned()),
    }
}

fn admit(session: &str) -> Command {
    Command::Admit {
        session_id: session.to_owned(),
        paths: vec!["held.rs".to_owned()],
        ttl_ms: TTL_MS,
    }
}

fn turn(session: &str) -> Command {
    Command::TakeTurn {
        workspace_id: WS.to_owned(),
        onto: "trunk".to_owned(),
        session_id: Some(session.to_owned()),
        ttl_ms: TTL_MS,
        turn_id: None,
        queue: None,
    }
}

fn build() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    must(
        &mut state,
        Command::WorkspaceRegister {
            workspace_id: WS.to_owned(),
            root: "/work/w".to_owned(),
        },
    );
    let members = (0..3)
        .map(|i| SwarmReservation {
            name: NAMES[i].to_owned(),
            host: "claude-code".to_owned(),
            session_id: HOME[i].to_owned(),
            lead: i == 0,
        })
        .collect();
    must(
        &mut state,
        Command::SwarmStart {
            swarm_id: SWARM.to_owned(),
            workspace_id: WS.to_owned(),
            members,
        },
    );
    for i in 0..3 {
        must(
            &mut state,
            Command::ObserveSwarm {
                swarm_id: SWARM.to_owned(),
                step: SwarmStep::Started {
                    member: NAMES[i].to_owned(),
                    pane_id: PANES[i].to_owned(),
                    pid: (i as u32) + 1,
                },
            },
        );
        must(&mut state, register(HOME[i]));
        must(
            &mut state,
            Command::SwarmAttach {
                swarm_id: SWARM.to_owned(),
                session_id: SessionId::from(HOME[i]),
                member: None,
                pane_id: None,
                join_event: None,
            },
        );
    }
    must(
        &mut state,
        Command::TaskAdd {
            session_id: HOME[0].to_owned(),
            title: "One".to_owned(),
        },
    );
    must(&mut state, admit(HOME[2]));
    must(&mut state, turn(HOME[2]));
    state
}

fn swarm_json(state: &State) -> serde_json::Value {
    serde_json::to_value(state).unwrap()
}

fn ledger_view(state: &State) -> String {
    let swarm = &swarm_json(state)["swarms"][SWARM];
    format!("{}|{}", swarm["ledger"], swarm["claim_history_by_task"])
}

fn snaps(state: &State) -> Vec<Snap> {
    let list = Command::TaskList {
        session_id: HOME[0].to_owned(),
        after: None,
    };
    match decide(state, &list, "model", T0).outcome {
        Outcome::TaskLedger { tasks, .. } => tasks
            .into_iter()
            .map(|task| Snap {
                state: task.state,
                owner: task.owner,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn task_count(state: &State) -> u8 {
    u8::try_from(snaps(state).len()).unwrap_or(u8::MAX)
}

fn one_holder(state: &State) -> bool {
    let value = swarm_json(state);
    let live: Vec<&str> = value["swarms"][SWARM]["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|member| member["state"] == "joined")
        .filter_map(|member| member["session_id"].as_str())
        .collect();
    let tasks = value["swarms"][SWARM]["ledger"].as_array();
    tasks
        .into_iter()
        .flatten()
        .all(|task| match task["owner"].as_str() {
            None => true,
            Some(owner) => {
                !value["replaced_sessions"]
                    .as_object()
                    .is_some_and(|map| map.contains_key(owner))
                    && live.contains(&owner)
            }
        })
}

fn names_claim(message: &str, id: &str) -> bool {
    message.contains(&format!("claimed by {id} after"))
}

fn same_authority(world: &World) -> bool {
    (0..3).all(|actor| {
        let session = world.session(actor);
        let now = world.now();
        decide(&world.core, &admit(session), "model", now).outcome
            == decide(&world.bare, &admit(session), "model", now).outcome
            && decide(&world.core, &turn(session), "model", now).outcome
                == decide(&world.bare, &turn(session), "model", now).outcome
    })
}

fn replay(origin: &State, world: &World) -> bool {
    let mut core = origin.clone();
    let mut bare = origin.clone();
    for event in &world.log {
        if apply(&mut core, event).is_err() {
            return false;
        }
        if !task_event(event) && apply(&mut bare, event).is_err() {
            return false;
        }
    }
    core == world.core && bare == world.bare
}

impl World {
    fn fresh(origin: &State) -> Self {
        Self {
            core: origin.clone(),
            bare: origin.clone(),
            shadow: None,
            log: Vec::new(),
            ticks: 0,
            replaced: [false, false],
            facts: [Fact::default(), Fact::default()],
            fair: true,
            rebind_same: true,
            task_only: true,
            boot_same: true,
            late_landed: false,
            contested: false,
            held: false,
        }
    }

    fn now(&self) -> u64 {
        T0 + u64::from(self.ticks) * TICK_MS
    }

    fn session(&self, actor: u8) -> &str {
        match actor {
            0 => HOME[0],
            1 | 2 => {
                let index = (actor - 1) as usize;
                if self.replaced[index] {
                    NEXT[index]
                } else {
                    HOME[actor as usize]
                }
            }
            _ => HOME[0],
        }
    }

    fn actor_of(&self, id: &str) -> Option<u8> {
        HOME.iter()
            .position(|session| *session == id)
            .map(|index| u8::try_from(index).unwrap_or(0))
            .or_else(|| {
                NEXT.iter()
                    .position(|session| *session == id)
                    .map(|index| u8::try_from(index + 1).unwrap_or(1))
            })
    }

    fn replaced_actor(&self, actor: u8) -> bool {
        actor > 0 && self.replaced[(actor - 1) as usize]
    }

    fn exec(&mut self, command: Command) -> DecisionOut {
        let task_command = matches!(
            command,
            Command::TaskAdd { .. } | Command::TaskUpdate { .. } | Command::TaskList { .. }
        );
        let decision = decide(&self.core, &command, "model", self.now());
        if task_command && decision.events.iter().any(|event| !task_event(event)) {
            self.task_only = false;
        }
        for event in &decision.events {
            apply(&mut self.core, event).expect("event applies");
            if !task_event(event) {
                apply(&mut self.bare, event).expect("bare event applies");
            }
            self.log.push(event.clone());
        }
        DecisionOut {
            events: decision.events,
            outcome: decision.outcome,
        }
    }

    fn mask(&self, session: &str) -> u16 {
        let mut mask = 0u16;
        let mut bit = 0u16;
        for task in 0..task_count(&self.core) {
            for op in 0..OPS.len() {
                let outcome = decide(
                    &self.core,
                    &update_cmd(session, task, u8::try_from(op).unwrap_or(0)),
                    "model",
                    self.now(),
                )
                .outcome;
                if !matches!(outcome, Outcome::Error { .. }) {
                    mask |= 1 << bit;
                }
                bit += 1;
            }
        }
        mask
    }

    fn current(&self, id: &str) -> String {
        self.actor_of(id)
            .map_or_else(|| id.to_owned(), |actor| self.session(actor).to_owned())
    }

    fn in_core_ids(&self, text: String) -> String {
        (0..2)
            .filter(|worker| self.replaced[*worker])
            .fold(text, |text, worker| {
                text.replace(HOME[worker + 1], NEXT[worker])
            })
    }

    fn judge_verify(&mut self, actor: u8, task: u8, before: &Snap, outcome: &Outcome) {
        if actor == 0 {
            return;
        }
        let fact = self.facts[task as usize];
        let message = match outcome {
            Outcome::Error { message, .. } => Some(message.as_str()),
            _ => None,
        };
        if before.state != TaskState::Open {
            let Some(owner) = before.owner.as_deref() else {
                return;
            };
            let member = self.actor_of(owner);
            if member == Some(actor) {
                return;
            }
            let holder = self.current(owner);
            let named = message.is_some_and(|m| {
                m.contains(&format!("{holder} holds task"))
                    || m.contains(&format!("{holder} completed task"))
            });
            if !named {
                self.fair = false;
            } else if fact.stale & bit(actor) != 0
                && matches!(before.state, TaskState::Claimed | TaskState::Blocked)
                && fact.last_old
                && fact.last == member
                && member.is_some_and(|m| self.replaced_actor(m))
            {
                self.held = true;
            }
        } else if fact.fresh & bit(actor) != 0 {
            if message.is_some() {
                self.fair = false;
            } else if fact.fresh_old & bit(actor) != 0 && self.replaced_actor(actor) {
                self.late_landed = true;
            }
        } else if fact.stale & bit(actor) != 0 {
            let current = fact.last.map(|last| self.session(last).to_owned());
            let named = current
                .as_deref()
                .is_some_and(|id| message.is_some_and(|m| names_claim(m, id)));
            if !named {
                self.fair = false;
            } else if fact.last_old && fact.last.is_some_and(|last| self.replaced_actor(last)) {
                self.contested = true;
            }
        } else if message.is_none() {
            self.fair = false;
        }
    }

    fn record(&mut self, task: u8, before: &Snap, to: TaskState, owner: Option<&str>, by: u8) {
        let held = before.owner.as_deref().and_then(|id| self.actor_of(id));
        let held_old = before.owner.as_deref().is_some_and(|id| HOME.contains(&id));
        let claimer = owner.and_then(|id| self.actor_of(id));
        let claimer_old = owner.is_some_and(|id| HOME.contains(&id));
        let fact = &mut self.facts[task as usize];
        if to == TaskState::Done && before.state != TaskState::Done {
            fact.dones = fact.dones.saturating_add(1);
        }
        if to == TaskState::Claimed && before.state != TaskState::Claimed {
            fact.epoch = fact.epoch.saturating_add(1);
            fact.stale |= fact.fresh;
            fact.fresh = 0;
            fact.fresh_old = 0;
            fact.last = claimer;
            fact.last_old = claimer_old;
        }
        if to != TaskState::Open || before.state == TaskState::Open {
            return;
        }
        let Some(member) = held else {
            return;
        };
        fact.fresh &= !bit(member);
        fact.fresh_old &= !bit(member);
        fact.stale &= !bit(member);
        if member != by && matches!(before.state, TaskState::Claimed | TaskState::Blocked) {
            fact.fresh |= bit(member);
            if held_old {
                fact.fresh_old |= bit(member);
            }
        }
    }

    fn add(&mut self) {
        let command = Command::TaskAdd {
            session_id: self.session(0).to_owned(),
            title: "Two".to_owned(),
        };
        let now = self.now();
        if let Some(shadow) = &mut self.shadow {
            drive(shadow, &command, now);
        }
        self.exec(command);
    }

    fn update(&mut self, actor: u8, task: u8, op: u8) {
        let before = snaps(&self.core);
        let Some(before) = before.get(task as usize).cloned() else {
            return;
        };
        let session = self.session(actor).to_owned();
        let decision = self.exec(update_cmd(&session, task, op));
        let now = self.now();
        if let Some(shadow) = &mut self.shadow {
            let mirror = drive(shadow, &update_cmd(HOME[actor as usize], task, op), now);
            if self.in_core_ids(format!("{:?}", mirror.outcome))
                != format!("{:?}", decision.outcome)
            {
                self.rebind_same = false;
            }
        }
        let action = OPS[op as usize];
        if action == TaskAction::Verify {
            self.judge_verify(actor, task, &before, &decision.outcome);
        }
        if action == TaskAction::Reopen && !matches!(decision.outcome, Outcome::Error { .. }) {
            self.facts[task as usize].dones = 0;
        }
        if let Some(Event::TaskChanged { to, owner, .. }) = decision.events.iter().find(|event| {
            matches!(event, Event::TaskChanged { task_id, .. } if task_id == &format!("t{}", task + 1))
        }) {
            self.record(task, &before, *to, owner.as_deref(), actor);
        }
    }

    fn rebind(&mut self, worker: u8) {
        let actor = worker + 1;
        let old = self.session(actor).to_owned();
        let new_id = NEXT[worker as usize];
        let before = self.mask(&old);
        self.shadow = Some(self.core.clone());
        self.exec(register(new_id));
        let decision = self.exec(Command::SwarmAttach {
            swarm_id: SWARM.to_owned(),
            session_id: SessionId::from(new_id),
            member: Some(NAMES[actor as usize].to_owned()),
            pane_id: Some(PANES[actor as usize].to_owned()),
            join_event: None,
        });
        if !decision
            .events
            .iter()
            .any(|event| matches!(event, Event::SwarmMemberRebound { .. }))
        {
            panic!(
                "rebind did not transfer {old} to {new_id}: {:?}",
                decision.outcome
            );
        }
        self.replaced[worker as usize] = true;
        if before != self.mask(new_id) {
            self.rebind_same = false;
        }
    }

    fn boot(&mut self) {
        let before = ledger_view(&self.core);
        let event = Event::Booted {
            generation: self.core.generation() + 1,
        };
        apply(&mut self.core, &event).expect("boot applies");
        apply(&mut self.bare, &event).expect("bare boot applies");
        if let Some(shadow) = &mut self.shadow {
            apply(shadow, &event).expect("shadow boot applies");
        }
        self.log.push(event);
        for actor in 0..3 {
            self.exec(register(self.session(actor)));
            let now = self.now();
            if let Some(shadow) = &mut self.shadow {
                drive(shadow, &register(HOME[actor as usize]), now);
            }
        }
        if ledger_view(&self.core) != before {
            self.boot_same = false;
        }
    }

    fn tick(&mut self) {
        self.ticks += 1;
        for event in expiry_events(&self.core, self.now()) {
            apply(&mut self.core, &event).expect("expiry applies");
            apply(&mut self.bare, &event).expect("bare expiry applies");
            self.log.push(event);
        }
        let now = self.now();
        if let Some(shadow) = &mut self.shadow {
            for event in expiry_events(shadow, now) {
                apply(shadow, &event).expect("shadow expiry applies");
            }
        }
    }
}

struct Ledger {
    origin: State,
}

impl Model for Ledger {
    type State = World;
    type Action = Action;

    fn init_states(&self) -> Vec<World> {
        vec![World::fresh(&self.origin)]
    }

    fn actions(&self, world: &World, actions: &mut Vec<Action>) {
        let tasks = task_count(&world.core);
        if tasks < 2 {
            actions.push(Action::Add);
        }
        for actor in 0..3 {
            for task in 0..tasks {
                for op in 0..u8::try_from(OPS.len()).unwrap_or(0) {
                    actions.push(Action::Update(actor, task, op));
                }
            }
        }
        if !world.replaced.iter().any(|done| *done) {
            actions.push(Action::Rebind(0));
            actions.push(Action::Rebind(1));
        }
        if world.core.generation() == 1 {
            actions.push(Action::Boot);
        }
        if world.ticks < 2 {
            actions.push(Action::Tick);
        }
    }

    fn within_boundary(&self, world: &World) -> bool {
        world
            .facts
            .iter()
            .all(|fact| u64::from(fact.epoch) <= MAX_EPOCH)
    }

    fn next_state(&self, last: &World, action: Action) -> Option<World> {
        let mut world = last.clone();
        match action {
            Action::Add => world.add(),
            Action::Update(actor, task, op) => world.update(actor, task, op),
            Action::Rebind(worker) => world.rebind(worker),
            Action::Boot => world.boot(),
            Action::Tick => world.tick(),
        }
        (world != *last).then_some(world)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(ONE_HOLDER, |_, world: &World| one_holder(&world.core)),
            Property::always(LATE_FAIR, |_, world: &World| world.fair),
            Property::always(REBIND_SAME, |_, world: &World| world.rebind_same),
            Property::always(ONE_DONE, |_, world: &World| {
                world.facts.iter().all(|fact| fact.dones <= 1)
            }),
            Property::always(REPLAY, |model: &Ledger, world: &World| {
                replay(&model.origin, world)
            }),
            Property::always(BOOT_SAME, |_, world: &World| world.boot_same),
            Property::always(CLAIM_GRANTS, |_, world: &World| {
                world.task_only && same_authority(world)
            }),
            Property::sometimes(LATE_LANDED, |_, world: &World| world.late_landed),
            Property::sometimes(CONTESTED, |_, world: &World| world.contested),
            Property::sometimes(HELD, |_, world: &World| world.held),
            Property::sometimes(DONE_ONCE, |_, world: &World| {
                world.facts.iter().any(|fact| fact.dones > 0)
            }),
        ]
    }
}

struct Run<C> {
    checker: C,
}

impl<C: Checker<Ledger>> Run<C> {
    fn trace(&self, property: &'static str) -> Option<String> {
        let path = self.checker.discovery(property)?;
        let lines: Vec<_> = path
            .into_actions()
            .into_iter()
            .map(|action| format!("{action:?}"))
            .collect();
        Some(lines.join("\n"))
    }
}

#[test]
fn rebind_keeps_late_verify_and_the_ledger_promises() {
    let started = Instant::now();
    let checker = Ledger { origin: build() }
        .checker()
        .target_max_depth(MAX_DEPTH)
        .threads(std::thread::available_parallelism().map_or(1, usize::from))
        .spawn_bfs()
        .join();
    eprintln!(
        "{} states, {} distinct, max depth {}, in {:?}",
        checker.state_count(),
        checker.unique_state_count(),
        checker.max_depth(),
        started.elapsed()
    );
    let run = Run { checker };
    let mut failed = Vec::new();
    for property in ALWAYS {
        if let Some(trace) = run.trace(property) {
            eprintln!("FAIL {property}\n{trace}");
            failed.push(property);
        }
    }
    for property in WITNESS {
        match run.trace(property) {
            Some(trace) => eprintln!("REACHED {property}\n{trace}"),
            None => {
                eprintln!("UNREACHABLE {property}");
                failed.push(property);
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}
