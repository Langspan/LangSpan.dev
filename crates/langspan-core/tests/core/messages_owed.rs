//! Nothing owed to a living session is dropped, however many messages and
//! sessions there are, and a briefing says how many still wait.
use crate::messages::withdraw;
use crate::records;

use std::collections::BTreeSet;

use langspan_core::{
    Command, Delivery, Event, HELD_MESSAGES, Outcome, Recipient, SnapshotRecord, State, apply,
    decide, messages_read,
};
use proptest::prelude::*;
use records::{Brief, SendMessage};
use serde_json::{Value, json};

fn send(state: &mut State, id: &str, workspace: &str, from: Option<&str>, to: Option<&str>) {
    let command = SendMessage {
        from: from.map(str::to_owned),
        to: to.map(str::to_owned),
        ..SendMessage::default()
    };
    records::run_ok(state, id, command.of(workspace, id), 10);
}

/// The messages one delivered briefing shows, and how many it says wait.
fn hears(state: &mut State, session: &str) -> (Vec<String>, u64) {
    let command = Brief {
        max_peers: 4,
        deliver: true,
        ..Brief::default()
    };
    match records::run(state, "brief", command.of(session), 10) {
        Outcome::Briefing { briefing } => {
            let more = serde_json::to_value(&briefing).unwrap()["more_messages"].as_u64();
            let texts = briefing.messages.into_iter().map(|m| m.text).collect();
            (texts, more.unwrap_or(0))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_briefing_records_all_it_showed_in_one_event_and_nothing_when_it_showed_none() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    for (id, to) in [("m1", None), ("m2", Some("bob")), ("m3", None)] {
        send(&mut state, id, "work", Some("alice"), to);
    }
    let command = Brief {
        max_peers: 4,
        deliver: true,
        ..Brief::default()
    }
    .of("bob");
    for stored in [1, 0] {
        let events = decide(&state, &command, "brief", 10).events;
        assert_eq!(events.len(), stored, "{events:?}");
        for event in events {
            apply(&mut state, &event).unwrap();
        }
    }
    assert!(!state.has_messages());
}

fn hears_all(state: &mut State, session: &str) -> Vec<String> {
    let mut all = Vec::new();
    loop {
        let (texts, _) = hears(state, session);
        if texts.is_empty() {
            return all;
        }
        all.extend(texts);
    }
}

fn is_repository(state: &mut State, workspace: &str, repository: &str) {
    let command = Command::ObserveWorkspaceGit {
        workspace_id: workspace.into(),
        repository_id: repository.into(),
        branch_ref: Some("refs/heads/main".into()),
    };
    records::run_ok(state, "git", command, 10);
}

#[test]
fn the_first_of_65_messages_arrives_first_and_the_rest_are_said_to_wait() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let ids: Vec<String> = (0..65).map(|n| format!("m{n}")).collect();
    for id in &ids {
        send(&mut state, id, "work", Some("alice"), Some("bob"));
    }
    assert_eq!(hears(&mut state, "bob"), (ids[..4].to_vec(), 61));
    assert_eq!(hears_all(&mut state, "bob"), ids[4..]);
}

#[test]
fn a_message_to_everyone_reaches_each_of_500_sessions_once_and_is_then_gone() {
    let names: Vec<String> = (0..500).map(|n| format!("s{n}")).collect();
    let sessions: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut state = records::ready_with("work", "/repos/work", &sessions);
    for n in 0..6 {
        send(&mut state, &format!("m{n}"), "work", Some("s0"), None);
    }
    let sent: Vec<String> = (0..6).map(|n| format!("m{n}")).collect();
    assert!(hears_all(&mut state, "s0").is_empty(), "its own messages");
    for session in &sessions[1..] {
        assert_eq!(hears_all(&mut state, session), sent, "{session}");
    }
    assert!(state.messages().values().all(|held| held.is_empty()));
}

#[test]
fn a_message_to_everyone_reaches_the_other_folders_of_the_repository() {
    let mut state = records::ready_with("work", "/repos/work", &["alice"]);
    for (workspace, session) in [("folder", "bob"), ("other", "dave")] {
        let register = records::workspace(workspace, format!("/repos/{workspace}"));
        records::run_ok(&mut state, workspace, register, 0);
        records::run_ok(&mut state, session, records::session(session, workspace), 0);
    }
    is_repository(&mut state, "work", "repo");
    is_repository(&mut state, "folder", "repo");
    is_repository(&mut state, "other", "another");
    send(&mut state, "m1", "work", Some("alice"), None);
    assert_eq!(hears_all(&mut state, "bob"), ["m1"]);
    assert!(hears_all(&mut state, "dave").is_empty());
}

/// Bob is back first after the restart. Carol, who has not said anything yet,
/// is still owed it.
#[test]
fn a_restart_drops_nothing_a_session_has_not_heard() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob", "carol"]);
    send(&mut state, "m1", "work", Some("alice"), None);
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    for session in ["bob", "carol"] {
        records::run_ok(&mut state, session, records::session(session, "work"), 0);
        assert_eq!(hears_all(&mut state, session), ["m1"], "{session}");
    }
}

#[test]
fn a_session_that_starts_later_is_not_owed_older_messages_to_everyone() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    send(&mut state, "old", "work", Some("alice"), None);
    records::run_ok(&mut state, "s", records::session("carol", "work"), 0);
    send(&mut state, "new", "work", Some("alice"), None);
    assert_eq!(hears_all(&mut state, "carol"), ["new"]);
    assert_eq!(hears_all(&mut state, "bob"), ["old", "new"]);
}

fn read_back(state: &State) -> State {
    let json = serde_json::to_string(&SnapshotRecord::of(state)).unwrap();
    let record: SnapshotRecord = serde_json::from_str(&json).unwrap();
    record.into_state()
}

/// The logs and snapshots that three earlier builds wrote: "m1" and "m4" to
/// everyone, which b read (28e79dda3 has no "m4"), then "m2" to everyone and
/// "m3" to b, unread. Only the last build gave them to c, in another folder.
#[test]
fn what_an_earlier_build_left_unread_is_heard_once_after_the_update() {
    macro_rules! written_by {
        ($build:literal) => {
            (
                include_str!(concat!("../fixtures/messages-", $build, ".jsonl")),
                include_str!(concat!("../fixtures/messages-", $build, ".snapshot.json")),
            )
        };
    }
    let c = ["read by b", "unread to everyone", "read out of order by b"];
    for ((log, stored), c) in [
        (written_by!("28e79dda3"), &[] as &[&str]),
        (written_by!("165f37c4f"), &[]),
        (written_by!("5015d8259"), &c),
    ] {
        let mut replayed = State::default();
        for line in log.lines() {
            apply(&mut replayed, &serde_json::from_str(line).unwrap()).unwrap();
        }
        let record: SnapshotRecord = serde_json::from_str(stored).unwrap();
        for mut state in [replayed, record.into_state()] {
            assert_eq!(read_back(&state), state);
            records::run_ok(&mut state, "late", records::session("late", "w1"), 0);
            let heard = hears_all(&mut state, "b");
            assert_eq!(heard, ["unread to b", "unread to everyone"]);
            assert_eq!(hears_all(&mut state, "c"), c);
            for session in ["a", "b", "c", "late"] {
                assert!(hears_all(&mut state, session).is_empty(), "{session}");
            }
            assert!(!state.has_messages());
        }
    }
}

/// What a build before this one stored: no places, and in `acknowledged` who has
/// a message. Bob has not heard the first and the third.
#[test]
fn the_unread_messages_of_an_earlier_builds_snapshot_are_each_heard_once() {
    let state = records::ready_with("work", "/repos/work", &["alice", "bob", "carol"]);
    let message = |id: &str, to: Value, acknowledged: &[&str]| {
        json!({"message_id": id, "workspace_id": "work", "from": "alice", "to": to,
            "text": id, "paths": [], "acknowledged": acknowledged})
    };
    let everyone = || json!({"kind": "everyone"});
    let bob = json!({"kind": "session", "session_id": "bob"});
    let mut stored = serde_json::to_value(SnapshotRecord::of(&state)).unwrap();
    stored["state"]["messages"] = json!({"work": [
        message("m4", bob, &[]),
        message("m3", everyone(), &[]),
        message("m2", everyone(), &["bob"]),
        message("m1", everyone(), &["carol"]),
    ]});
    stored["state"]["message_history"] =
        json!({"work": [message("m0", everyone(), &["bob", "carol"])]});
    stored["state"]["dropped_messages"] = json!({"work": ["m-gone"]});
    stored["state"]["retracted_notices"] = json!({"bob": [{"message_id": "m9",
        "workspace_id": "work", "from": "alice", "text": "m9"}]});
    let record: SnapshotRecord = serde_json::from_value(stored).unwrap();
    let mut state = record.into_state();
    assert_eq!(read_back(&state), state);
    assert_eq!(hears_all(&mut state, "bob"), ["m4", "m1", "m3"]);
    assert_eq!(hears_all(&mut state, "carol"), ["m2", "m3"]);
    assert!(hears_all(&mut state, "alice").is_empty());
    assert!(!state.has_messages());
}

/// An earlier build ignores the event that gives a message to the whole
/// repository, and its own log has none: there a message to everyone was for
/// the folder it was sent in.
#[test]
fn an_earlier_builds_message_to_everyone_stays_in_its_folder() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let register = records::workspace("folder", "/repos/folder");
    records::run_ok(&mut state, "f", register, 0);
    records::run_ok(&mut state, "s", records::session("carol", "folder"), 0);
    is_repository(&mut state, "work", "repo");
    is_repository(&mut state, "folder", "repo");
    let command = SendMessage {
        from: Some("alice".into()),
        ..SendMessage::default()
    };
    let decision = decide(&state, &command.of("work", "old"), "old", 10);
    apply(&mut state, &decision.events[0]).unwrap();
    send(&mut state, "new", "folder", Some("carol"), None);
    assert!(hears_all(&mut state, "carol").is_empty());
    let mut heard = hears_all(&mut state, "bob");
    heard.sort();
    assert_eq!(heard, ["new", "old"]);
}

/// A session that never reads cannot make the list grow without end, and is
/// told when something it was owed is gone.
#[test]
fn a_silent_session_holds_back_a_bounded_number_of_messages() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let command = SendMessage {
        from: Some("alice".into()),
        ..SendMessage::default()
    };
    let sent = decide(&state, &command.of("work", "news"), "m", 10).events;
    for _ in 0..HELD_MESSAGES + 3 {
        apply(&mut state, &sent[0]).unwrap();
    }
    assert_eq!(state.messages()["work"].len(), HELD_MESSAGES + 1);
    let (first, more) = hears(&mut state, "bob");
    assert!(first[0].contains("the oldest were dropped"), "{first:?}");
    assert_eq!(more as usize, HELD_MESSAGES + 1 - first.len());
}

const FOLDERS: [(&str, Option<&str>); 4] = [
    ("work", Some("repo")),
    ("folder", Some("repo")),
    ("other", Some("another")),
    ("plain", None),
];
const SESSIONS: usize = 8;

#[derive(Debug, Clone)]
enum Step {
    Send { from: usize, to: Option<usize> },
    Brief { session: usize, written: usize },
    Withdraw { from: usize },
    End { session: usize },
    Restart,
    Compact,
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let session = || 0..SESSIONS;
    let step = prop_oneof![
        6 => (session(), prop::option::of(session())).prop_map(|(from, to)| Step::Send { from, to }),
        6 => (session(), 0_usize..16)
            .prop_map(|(session, written)| Step::Brief { session, written }),
        1 => session().prop_map(|from| Step::Withdraw { from }),
        1 => session().prop_map(|session| Step::End { session }),
        1 => Just(Step::Restart),
        1 => Just(Step::Compact),
    ];
    prop::collection::vec(step, 1..80)
}

/// The sessions, what each is owed, and the log so far.
struct World {
    state: State,
    log: Vec<Event>,
    owed: Vec<BTreeSet<String>>,
    next: usize,
}

fn folder(session: usize) -> (&'static str, Option<&'static str>) {
    FOLDERS[session % FOLDERS.len()]
}

impl World {
    fn new() -> Self {
        let mut state = records::booted();
        for (name, repository) in FOLDERS {
            let register = records::workspace(name, format!("/repos/{name}"));
            records::run_ok(&mut state, name, register, 0);
            if let Some(repository) = repository {
                is_repository(&mut state, name, repository);
            }
        }
        let mut world = Self {
            state,
            log: Vec::new(),
            owed: vec![BTreeSet::new(); SESSIONS],
            next: 0,
        };
        (0..SESSIONS).for_each(|session| world.start(session));
        world
    }

    fn apply(&mut self, events: Vec<Event>) {
        for event in events {
            apply(&mut self.state, &event).unwrap();
            self.note(&event);
            self.log.push(event);
        }
    }

    /// Who is owed a message once `event` is in the log.
    fn note(&mut self, event: &Event) {
        let Event::MessageSent { message, .. } = event else {
            return;
        };
        let room = FOLDERS
            .iter()
            .find(|(name, _)| *name == message.workspace_id);
        let (home, repository) = *room.unwrap();
        for session in 0..SESSIONS {
            let name = format!("s{session}");
            let (folder, theirs) = folder(session);
            let ended = |name| self.state.activity().get(name).is_some_and(|a| a.ended);
            let owed = match &message.to {
                Recipient::Session { session_id } => *session_id == name,
                _ => {
                    !ended(&name)
                        && message.from.as_ref() != Some(&name)
                        && (folder == home || (theirs.is_some() && theirs == repository))
                }
            };
            if owed {
                self.owed[session].insert(message.message_id.clone());
            }
        }
    }

    fn run(&mut self, command: &Command) -> Outcome {
        self.next += 1;
        let id = format!("r{}", self.next);
        if matches!(command, Command::RetractMessage { .. }) {
            let (outcome, events) = withdraw(&mut self.state, &self.log, &id, command, 10);
            for event in events {
                if let Event::MessageRetracted { message_id, .. } = &event {
                    self.owed.iter_mut().for_each(|owed| {
                        owed.remove(message_id);
                    });
                }
                self.note(&event);
                self.log.push(event);
            }
            return outcome;
        }
        let decision = decide(&self.state, command, &id, 10);
        self.apply(decision.events);
        decision.outcome
    }

    fn start(&mut self, session: usize) {
        let register = records::session(format!("s{session}"), folder(session).0);
        self.run(&register);
    }

    /// One hook: the messages of its briefing at the bits set in `written`
    /// reached the agent.
    fn brief(&mut self, session: usize, written: usize) -> usize {
        self.start(session);
        let name = format!("s{session}");
        let command = Brief {
            max_peers: 4,
            deliver: true,
            confirm_messages: true,
            ..Brief::default()
        };
        let Outcome::Briefing { briefing } = self.run(&command.of(&name)) else {
            panic!("no briefing");
        };
        let shown = briefing.messages.iter().enumerate();
        let placed: Vec<String> = shown
            .filter(|(at, _)| written >> at & 1 == 1)
            .map(|(_, message)| message.message_id.clone())
            .collect();
        for id in &placed {
            assert!(self.owed[session].remove(id), "{name} was not owed {id}");
        }
        let generation = self.state.generation();
        let read = messages_read(&name, placed, Delivery::Briefing, 10, generation);
        self.apply(Vec::from_iter(read));
        briefing.messages.len()
    }

    fn step(&mut self, step: &Step) {
        match *step {
            Step::Send { from, to } => {
                self.start(from);
                let to = to.filter(|to| *to != from && folder(*to) == folder(from));
                let command = SendMessage {
                    from: Some(format!("s{from}")),
                    to: to.map(|to| format!("s{to}")),
                    ..SendMessage::default()
                };
                records::ok(self.run(&command.of(folder(from).0, "news")));
            }
            Step::Brief { session, written } => {
                self.brief(session, written);
            }
            Step::Withdraw { from } => {
                self.run(&Command::RetractMessage {
                    workspace_id: folder(from).0.into(),
                    from: Some(format!("s{from}")),
                    message_id: None,
                    sender_source: None,
                });
            }
            Step::End { session } => {
                let session_id = format!("s{session}");
                self.run(&Command::SessionEnd { session_id });
                let direct: BTreeSet<String> = (self.log.iter())
                    .filter_map(|event| match event {
                        Event::MessageSent { message, .. }
                            if matches!(message.to, Recipient::Session { .. }) =>
                        {
                            Some(message.message_id.clone())
                        }
                        _ => None,
                    })
                    .collect();
                self.owed[session].retain(|id| direct.contains(id));
            }
            Step::Restart => {
                let generation = self.state.generation() + 1;
                self.apply(vec![Event::Booted { generation }]);
            }
            Step::Compact => {
                let read = read_back(&self.state);
                assert_eq!(read, self.state);
                self.state = read;
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// In any order of sending, hooks whose output was not written, a
    /// restart, a compaction and sessions that end, each session hears what
    /// it is owed, and only that.
    #[test]
    fn every_message_owed_is_heard_and_no_other(steps in steps()) {
        let mut world = World::new();
        for step in &steps {
            world.step(step);
        }
        for session in 0..SESSIONS {
            while world.brief(session, 0b1111) > 0 {}
            prop_assert!(world.owed[session].is_empty(), "s{session}: {:?}", world.owed[session]);
        }
        prop_assert!(!world.state.messages().values().any(|held| !held.is_empty()));
    }
}
