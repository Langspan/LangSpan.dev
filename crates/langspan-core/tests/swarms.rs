//! The swarm contract through wire commands and replay, with a caller-controlled clock.
use langspan_core::{Command, Decision, Event, State, apply, decide};
use proptest::prelude::*;
use serde_json::{Value, json};

#[path = "swarms/add.rs"]
mod add_tests;

#[path = "swarms/headless.rs"]
mod headless;

#[path = "swarms/join_observation.rs"]
mod join_observation;

#[path = "swarms/rebind.rs"]
mod rebind;

#[path = "swarms/reserved_recipient.rs"]
mod reserved_recipient;

#[test]
fn a_pane_closing_after_session_end_confirms_one_exit_and_one_placed_notice() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 0, 1);
    for n in 1..=2 {
        r.register(n, "w");
        r.ok(started(n), 1, 1);
        r.ok(attach(n), 2, 1);
    }
    let ended = r.send(json!({"op":"session_end","session_id":id(2)}), 3);
    assert!(
        ended
            .events
            .iter()
            .any(|e| matches!(e, Event::SwarmMemberExited { .. }))
    );
    let close = json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"pane_closed","member":"claude-2"}});
    assert!(matches!(
        &r.send(close.clone(), 4).events[..],
        [Event::SwarmPaneClosed { .. }]
    ));
    r.ok(close, 5, 0);
    let mut deliver = brief(1);
    deliver["deliver"] = true.into();
    deliver["confirm"] = true.into();
    deliver["changes_only"] = true.into();
    let first = serde_json::to_value(r.send(deliver.clone(), 6).outcome).unwrap();
    let notices = &first["briefing"]["swarm"]["notices"];
    assert_eq!(notices[0][1], "claude-2 left the swarm: its pane closed.");
    let mut replay = State::default();
    for e in &r.log {
        apply(&mut replay, e).unwrap();
    }
    assert_eq!(r.state, replay);
    r.state = replay;
    assert_eq!(
        r.ok(brief(1), 7, 0)["briefing"]["swarm"]["notices"],
        *notices
    );
    r.ok(
        json!({"op":"confirm_told","session_id":id(1),"keys":[notices[0][0]]}),
        8,
        1,
    );
    assert!(
        r.ok(brief(1), 9, 0)["briefing"]["swarm"]
            .get("notices")
            .is_none()
    );
}

#[derive(Default)]
struct Run {
    state: State,
    log: Vec<Event>,
}

#[test]
fn expiry_of_both_members_ends_the_swarm() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 0, 1);
    for n in 1..=2 {
        r.register(n, "w");
        r.ok(started(n), 1, 1);
        r.ok(attach(n), 2, 1);
        r.ok(json!({"op":"session_seen", "session_id":id(n)}), 3, 1);
    }
    let now = 3 + 24 * 60 * 60 * 1000;
    for event in langspan_core::expiry_events(&r.state, now) {
        apply(&mut r.state, &event).unwrap();
    }
    assert_eq!(r.dashboard(now)["swarms"][0]["ended"]["reason"], "all_left");
}

#[test]
fn ended_run_clears_the_departed_leads_wait() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 0, 1);
    r.ok(started(1), 1, 1);
    r.ok(json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"pane_closed","member":"claude-1"}}), 2, 1);
    assert_eq!(r.first(2)["kind"], "question");
    r.ok(
        json!({"op":"swarm_end","swarm_id":"s1","confirmed":true}),
        3,
        1,
    );
    let view = &r.dashboard(4)["swarms"][0];
    assert!(view["waiting"].is_null());
    assert!(view["members"][0]["waiting"].is_null());
}

#[test]
fn ended_run_keeps_claimed_tasks_and_suppresses_exit_notices() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 3), 0, 1);
    for n in [2, 3] {
        r.register(n, "w");
        r.ok(started(n), 1, 1);
        r.ok(attach(n), 2, 1);
    }
    r.ok(
        json!({"op":"task_add","session_id":id(2),"title":"Investigate"}),
        3,
        1,
    );
    r.ok(
        json!({"op":"task_update","session_id":id(2),"task_id":"t1","action":"claim"}),
        3,
        1,
    );
    let close = |n| json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"pane_closed","member":format!("claude-{n}")}});
    r.ok(close(3), 4, 1);
    assert_eq!(r.dashboard(4)["swarms"][0]["notice_count"], 1);
    r.ok(
        json!({"op":"swarm_end","swarm_id":"s1","confirmed":true}),
        5,
        1,
    );
    let end = r.send(json!({"op":"session_end","session_id":id(2)}), 6);
    r.ok(close(2), 7, 1);
    let snapshot = serde_json::to_value(langspan_core::SnapshotRecord::of(&r.state)).unwrap();
    let swarm = &snapshot["state"]["swarms"]["s1"];
    assert_eq!(swarm["ledger"][0]["state"], "claimed");
    assert_eq!(swarm["pending_notices"].as_array().unwrap().len(), 1);
    assert!(end.events.iter().any(|e| matches!(
        e,
        Event::SwarmMemberExited {
            notify_lead: false,
            ..
        }
    )));
    assert!(r.dashboard(7)["swarms"][0]["notice_count"].is_null());
}

impl Run {
    fn send(&mut self, command: Value, now: u64) -> Decision {
        let command: Command = serde_json::from_value(command).unwrap();
        let result = decide(&self.state, &command, "req", now);
        for event in &result.events {
            apply(&mut self.state, event).unwrap();
            self.log.push(event.clone());
        }
        result
    }

    fn ok(&mut self, command: Value, now: u64, count: usize) -> Value {
        let d = self.send(command, now);
        let outcome = serde_json::to_value(d.outcome).unwrap();
        assert_ne!(outcome["type"], "error", "{outcome}");
        assert_eq!(d.events.len(), count);
        outcome
    }

    fn refuse(&mut self, command: Value) -> Value {
        let d = self.send(command, 0);
        assert!(d.events.is_empty());
        let out = serde_json::to_value(d.outcome).unwrap();
        assert_eq!(out["type"], "error");
        out
    }

    fn workspace(&mut self, w: &str) {
        self.ok(
            json!({"op":"workspace_register","workspace_id":w,"root":format!("/work/{w}")}),
            0,
            1,
        );
    }

    fn register(&mut self, n: usize, w: &str) {
        self.ok(
            json!({"op":"session_register","workspace_id":w,"session_id":id(n)}),
            0,
            1,
        );
    }

    fn dashboard(&mut self, now: u64) -> Value {
        self.ok(json!({"op":"dashboard"}), now, 0)["dashboard"].clone()
    }

    fn first(&mut self, now: u64) -> Value {
        self.dashboard(now)["swarms"][0]["waiting"].clone()
    }
}

fn id(n: usize) -> String {
    format!("claude-code.agent{n}")
}

fn start(s: &str, w: &str, count: usize) -> Value {
    let members: Vec<_> = (1..=count)
        .map(|n| {
            json!({"name":format!("claude-{n}"),
        "host":"claude-code","session_id":id(n),"lead":n==1})
        })
        .collect();
    json!({"op":"swarm_start","swarm_id":s,"workspace_id":w,"members":members})
}

fn attach(n: usize) -> Value {
    json!({"op":"swarm_attach","session_id":id(n),"swarm_id":"s1"})
}
fn started(n: usize) -> Value {
    json!({"op":"observe_swarm","swarm_id":"s1",
    "step":{"step":"started","member":format!("claude-{n}"),"pane_id":format!("%{n}"),"pid":n}})
}
fn wait(n: usize, kind: Option<&str>) -> Value {
    json!({"op":"observe_session_waiting","session_id":id(n),"waiting":kind})
}

#[test]
fn a_pending_permission_keeps_the_edit_held_after_sixty_seconds() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 0, 1);
    for n in 1..=2 {
        r.register(n, "w");
        r.ok(attach(n), 1, 1);
    }
    let edit = json!({
        "op":"admit_tool", "session_id":id(1), "paths":["a.rs"], "ttl_ms":30_000,
        "operation":{"operation_id":"edit", "source":"claude-code", "tool":"Edit",
                     "input_digest":"a".repeat(64)}
    });
    assert!(matches!(
        r.send(edit, 2).outcome,
        langspan_core::Outcome::Admitted { .. }
    ));
    r.ok(wait(1, Some("permission")), 3, 1);
    let peer = serde_json::from_value(json!({
        "op":"admit", "session_id":id(2), "paths":["a.rs"], "ttl_ms":30_000
    }))
    .unwrap();
    let competing = decide(&r.state, &peer, "peer", 60_003).outcome;
    assert!(
        matches!(competing, langspan_core::Outcome::Conflict { .. }),
        "{competing:?}"
    );
    assert!(langspan_core::expiry_events(&r.state, 60_003).is_empty());
    r.ok(wait(1, None), 60_004, 1);
    assert!(matches!(
        decide(&r.state, &peer, "retry", 60_005).outcome,
        langspan_core::Outcome::Admitted { .. }
    ));
}

fn brief(n: usize) -> Value {
    json!({"op":"brief","session_id":id(n),"max_peers":4,"deliver":false})
}

#[test]
fn limits_and_reservations_are_checked_before_recording() {
    let mut r = Run::default();
    r.workspace("w");
    r.workspace("other");
    r.refuse(start("s1", "w", 5));
    r.refuse(start("s1", "w", 0));
    let mut unsupported = start("s1", "w", 1);
    unsupported["members"][0]["host"] = json!("cursor");
    assert_eq!(r.refuse(unsupported)["code"], "host_not_offered");
    r.ok(start("s1", "w", 4), 1, 1);
    assert!(
        r.refuse(start("s2", "w", 1))["message"]
            .as_str()
            .unwrap()
            .contains("langspan swarm stop")
    );
    r.register(4, "other");
    r.refuse(attach(4));
    r.register(5, "w");
    r.refuse(attach(5));
    assert!(r.ok(brief(5), 3, 0)["briefing"]["swarm"].is_null());
    r.ok(json!({"op":"swarm_stop","swarm_id":"s1"}), 4, 1);
    assert!(r.dashboard(5)["swarms"].is_null());
    let mut next = start("s2", "w", 1);
    next["members"][0]["session_id"] = json!(id(6));
    r.ok(next, 5, 1);
}

#[test]
fn disjoint_workspaces_can_run_concurrently_and_stop_independently() {
    let mut r = Run::default();
    r.workspace("w");
    r.workspace("other");
    r.ok(start("s1", "w", 1), 1, 1);
    let remove = json!({"op":"workspace_remove","workspace_id":"w","apply":true});
    assert_eq!(r.refuse(remove.clone())["code"], "workspace_busy");
    let mut other = start("s2", "other", 1);
    other["members"][0]["session_id"] = json!(id(2));
    r.ok(other, 2, 1);
    let stop = json!({"op":"swarm_stop","swarm_id":"s1"});
    let stopped = r.ok(stop.clone(), 3, 1);
    assert_eq!(stopped["swarm"]["members"][0]["state"], "reserved");
    assert_eq!(r.ok(stop, 4, 0), stopped);
    r.ok(remove, 5, 1);
    assert_eq!(r.dashboard(6)["swarms"][0]["swarm_id"], "s2");
}

#[test]
fn attach_racing_the_launcher_preserves_the_pane_and_the_brief() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 1, 1);
    r.register(1, "w");
    r.ok(attach(1), 2, 1);
    r.ok(attach(1), 3, 0);
    r.ok(started(1), 4, 1);
    r.ok(started(1), 5, 0);
    let brief = &r.ok(brief(1), 6, 0)["briefing"]["swarm"];
    assert_eq!(brief["is_lead"], true);
    assert_eq!(brief["lead"], id(1));
    assert_eq!(brief["max_members"], 4);
    assert_eq!(brief["members"][1]["session_id"], id(2));
    let member = &r.dashboard(30_000)["swarms"][0]["members"][0];
    assert_eq!(member["state"], "joined");
    assert_eq!(member["pane"]["pane_id"], "%1");
    r.ok(
        json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"exited","member":"claude-1"}}),
        7,
        1,
    );
    assert!(r.ok(self::brief(1), 8, 0)["briefing"]["swarm"].is_null());
    r.refuse(attach(1));
    let mut replay = State::default();
    for event in r.log {
        let stored = serde_json::to_vec(&event).unwrap();
        apply(&mut replay, &serde_json::from_slice(&stored).unwrap()).unwrap();
    }
    assert_eq!(r.state, replay);
}

#[test]
fn dashboard_ranks_waits_and_derives_not_joined_after_twenty_seconds() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 4), 1, 1);
    for n in 1..=4 {
        r.ok(started(n), 2, 1);
        if n < 4 {
            r.register(n, "w");
            r.ok(attach(n), 3, 1);
        }
    }
    r.ok(wait(2, Some("idle")), 4, 1);
    r.ok(wait(1, Some("idle")), 5, 1);
    assert_eq!(r.first(20_002)["session_id"], id(1));
    assert_eq!(r.first(20_003)["kind"], "not_joined");
    let members = &r.dashboard(20_003)["swarms"][0]["members"];
    assert_eq!(members[3]["waiting"]["kind"], "not_joined");
    assert_eq!(members[3]["waiting"]["wait_source"], "unknown");
    assert_eq!(members[1]["waiting"]["kind"], "idle");
    assert!(members[2]["waiting"].is_null());
    r.ok(wait(2, Some("question")), 21_000, 1);
    r.ok(wait(3, Some("permission")), 22_000, 1);
    r.ok(wait(1, Some("permission")), 23_000, 1);
    r.ok(wait(3, Some("permission")), 24_000, 0);
    assert_eq!(r.first(25_000)["session_id"], id(3));
    r.ok(wait(3, None), 26_000, 1);
    assert_eq!(r.first(26_000)["session_id"], id(1));
    r.ok(wait(1, None), 27_000, 1);
    assert_eq!(r.first(27_000)["session_id"], id(2));
    r.register(4, "w");
    r.ok(attach(4), 28_000, 1);
    r.ok(wait(2, None), 29_000, 1);
    assert!(r.first(29_000).is_null());
}

#[test]
fn ending_the_registered_session_retires_its_wait_and_pane_membership() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 1), 1, 1);
    r.register(1, "w");
    r.ok(attach(1), 2, 1);
    r.ok(wait(1, Some("permission")), 3, 1);
    let ended = r.send(json!({"op":"session_end","session_id":id(1)}), 4);
    assert!(
        ended
            .events
            .iter()
            .any(|e| matches!(e, Event::SwarmMemberExited { .. }))
    );
    assert!(r.first(5).is_null());
    assert_eq!(r.dashboard(5)["swarms"][0]["ended"]["reason"], "all_left");
    assert_eq!(r.dashboard(5)["swarms"][0]["members"][0]["state"], "exited");
}

#[test]
fn a_roster_pane_or_report_that_breaks_the_reservation_is_refused() {
    let mut r = Run::default();
    r.workspace("w");
    let mut two_leads = start("s1", "w", 2);
    two_leads["members"][1]["lead"] = json!(true);
    r.refuse(two_leads);
    let mut no_lead = start("s1", "w", 1);
    no_lead["members"][0]["lead"] = json!(false);
    r.refuse(no_lead);
    let mut other_host = start("s1", "w", 1);
    other_host["members"][0]["session_id"] = json!("codex.agent1");
    r.refuse(other_host);
    r.register(3, "w");
    r.refuse(start("s1", "w", 3));
    r.ok(start("s1", "w", 2), 1, 1);
    r.ok(started(1), 2, 1);
    let mut moved = started(1);
    moved["step"]["pane_id"] = json!("%9");
    r.refuse(moved);
    r.register(1, "w");
    r.refuse(wait(1, Some("idle")));
    r.ok(
        json!({"op":"session_register","workspace_id":"w","session_id":id(2),"headless":true}),
        3,
        1,
    );
    r.refuse(attach(2));
}

#[test]
fn a_restart_preserves_the_time_a_started_pane_has_waited_to_join() {
    use langspan_core::ClockAnchor;
    let mut r = Run::default();
    let boot = |r: &mut Run, generation, clock_ms, wall_ms| {
        apply(&mut r.state, &Event::Booted { generation }).unwrap();
        apply(
            &mut r.state,
            &Event::ClockAnchored {
                anchor: ClockAnchor {
                    generation,
                    clock_ms,
                    wall_ms,
                },
            },
        )
        .unwrap();
    };
    boot(&mut r, 1, 100, 1_000_000);
    r.workspace("w");
    r.ok(start("s1", "w", 1), 100, 1);
    r.ok(started(1), 200, 1);
    boot(&mut r, 2, 10, 1_015_000);
    assert!(r.first(5_110).is_null());
    assert_eq!(r.first(5_111)["kind"], "not_joined");
}

#[test]
fn opened_location_replays_and_server_loss_ends_only_that_run() {
    let mut r = Run::default();
    r.workspace("w");
    r.workspace("other");
    let mut other = start("s2", "other", 1);
    other["members"][0]["session_id"] = id(3).into();
    r.ok(other, 0, 1);
    let reserved = r.ok(start("s1", "w", 2), 1, 1);
    assert!(reserved["swarm"]["terminal"].is_null());
    let observe = |step| json!({"op":"observe_swarm","swarm_id":"s1","step":step});
    let terminal = json!({"socket_path":"/tmp/tmux-501/owner","control_pane":"%0",
        "window_id":"@1","target":{"kind":"enclosing","session_id":"$2"}});
    let opened = observe(json!({"step":"opened","terminal":terminal}));
    r.refuse(observe(json!({"step":"server_gone"})));
    r.ok(opened.clone(), 2, 1);
    r.ok(opened, 3, 0);
    let mut moved = terminal.clone();
    moved["window_id"] = "@2".into();
    r.refuse(observe(json!({"step":"opened","terminal":moved})));
    r.ok(started(1), 4, 1);
    r.register(2, "w");
    r.ok(attach(2), 5, 1);
    r.ok(
        json!({"op":"task_add","session_id":id(2),"title":"Continue"}),
        5,
        1,
    );
    r.ok(
        json!({"op":"task_update","session_id":id(2),"task_id":"t1","action":"claim"}),
        5,
        1,
    );
    let mut replay = State::default();
    for event in &r.log {
        apply(
            &mut replay,
            &serde_json::from_slice(&serde_json::to_vec(event).unwrap()).unwrap(),
        )
        .unwrap();
    }
    assert_eq!(r.state, replay);
    r.state = replay;
    let view = r.ok(json!({"op":"swarm_get","workspace_id":"w"}), 6, 0);
    assert_eq!(view["swarm"]["terminal"], terminal);
    assert_eq!(view["swarm"]["members"][1]["state"], "joined");
    let gone = observe(json!({"step":"server_gone"}));
    let ended = r.ok(gone.clone(), 7, 3);
    assert_eq!(ended["swarm"]["ended"]["reason"], "server_gone");
    for member in ended["swarm"]["members"].as_array().unwrap() {
        assert_eq!(member["state"], "exited");
    }
    r.ok(gone, 8, 0);
    r.refuse(attach(2));
    let remaining = r.dashboard(9)["swarms"].clone();
    assert_eq!(remaining.as_array().unwrap().len(), 1);
    assert_eq!(remaining[0]["swarm_id"], "s2");
    let snapshot = serde_json::to_value(langspan_core::SnapshotRecord::of(&r.state)).unwrap();
    let task = &snapshot["state"]["swarms"]["s1"]["ledger"][0];
    assert_eq!(task["state"], "open");
    assert!(task["owner"].is_null());
    assert_eq!(task["reason"], "server_gone");
}

proptest! {
    #[test]
    fn waiting_changes_emit_exactly_once(sequence in prop::collection::vec(0u8..4, 1..48)) {
        let mut r = Run::default();
        r.workspace("w");
        r.ok(start("s1","w",1),1,1);
        r.register(1,"w");
        r.ok(attach(1),2,1);
        let mut previous = None;
        for (i, value) in sequence.into_iter().enumerate() {
            let kind = [None,Some("permission"),Some("question"),Some("idle")][usize::from(value)];
            let now = i as u64 + 3;
            r.ok(wait(1,kind),now,usize::from(previous != kind));
            let first = r.first(now);
            prop_assert_eq!(first["kind"].as_str(), kind);
            previous = kind;
        }
    }
}

fn add(by: usize, new_member: usize) -> Value {
    json!({"op":"swarm_add","swarm_id":"s1","by":id(by),"host":"claude-code","session_id":id(new_member)})
}

#[test]
fn only_the_joined_lead_can_request_a_member() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 1, 1);
    for n in 1..=3 {
        r.register(n, "w");
    }
    let command = serde_json::from_value(add(1, 4)).unwrap();
    assert_eq!(
        langspan_core::authority(&command),
        langspan_core::Authority::Coordination
    );
    assert_eq!(r.refuse(add(1, 4))["code"], "not_swarm_lead");
    r.ok(attach(1), 2, 1);
    r.ok(attach(2), 2, 1);
    assert_eq!(r.refuse(add(2, 4))["code"], "not_swarm_lead");
    assert_eq!(r.refuse(add(3, 4))["code"], "not_swarm_lead");
    assert_eq!(
        r.ok(add(1, 4), 3, 1)["swarm"]["members"][2]["state"],
        "requested"
    );
}

#[test]
fn only_the_joined_lead_or_confirmed_owner_can_end() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 1, 1);
    for n in 1..=3 {
        r.register(n, "w");
    }
    let end = |n| json!({"op":"swarm_end","swarm_id":"s1","by":id(n)});
    assert_eq!(
        langspan_core::authority(&serde_json::from_value(end(1)).unwrap()),
        langspan_core::Authority::Coordination
    );
    r.refuse(end(1));
    r.ok(attach(1), 2, 1);
    r.ok(attach(2), 2, 1);
    for n in [2, 3] {
        let mut forged = end(n);
        forged["confirmed"] = true.into();
        assert_eq!(r.refuse(forged)["code"], "not_swarm_lead");
    }
    let mut owner = json!({"op":"swarm_end","swarm_id":"s1"});
    r.refuse(owner.clone());
    let saved = r.state.clone();
    assert_eq!(r.ok(end(1), 3, 1)["swarm"]["ended"]["reason"], "lead_ended");
    r.state = saved;
    owner["confirmed"] = true.into();
    assert_eq!(r.ok(owner, 3, 1)["swarm"]["ended"]["reason"], "owner_ended");
}

#[test]
fn outstanding_tasks_block_lead_end_and_confirmed_owner_can_end_anyway() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 1), 0, 1);
    r.register(1, "w");
    r.ok(attach(1), 1, 1);
    for task in ["t1", "t2"] {
        r.ok(
            json!({"op":"task_add","session_id":id(1),"title":"Investigate"}),
            2,
            1,
        );
        r.ok(
            json!({"op":"task_update","session_id":id(1),"task_id":task,"action":"claim"}),
            2,
            1,
        );
    }
    r.ok(json!({"op":"task_update","session_id":id(1),"task_id":"t2","action":"block","reason":"Waiting"}),3,1);
    let error = r.refuse(json!({"op":"swarm_end","by":id(1),"swarm_id":"s1"}));
    for task in ["t1", "t2"] {
        assert!(error["message"].as_str().unwrap().contains(task));
    }
    r.ok(
        json!({"op":"swarm_end","swarm_id":"s1","confirmed":true}),
        4,
        1,
    );
    r.refuse(add(1, 2));
    r.refuse(wait(1, Some("question")));
    r.refuse(json!({"op":"task_add","session_id":id(1),"title":"Later"}));
}

#[test]
fn hook_waits_identify_their_source_and_clear_with_the_wait() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 1), 0, 1);
    r.register(1, "w");
    r.ok(attach(1), 1, 1);
    for kind in ["idle", "permission", "question"] {
        r.ok(wait(1, Some(kind)), 2, 1);
        let view = r.dashboard(3);
        assert_eq!(
            view["swarms"][0]["members"][0]["waiting"]["wait_source"],
            "hooks"
        );
    }
    r.ok(wait(1, None), 4, 1);
    assert!(
        r.dashboard(5)["swarms"][0]["members"][0]
            .get("waiting")
            .is_none()
    );
}

#[test]
fn legacy_swarm_snapshot_and_log_agree_on_the_next_decision() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 1), 0, 1);
    r.register(1, "w");
    r.ok(attach(1), 1, 1);
    r.ok(wait(1, Some("idle")), 2, 1);
    let mut snapshot = serde_json::to_value(&r.state).unwrap();
    let member = snapshot["swarms"]["s1"]["members"][0]
        .as_object_mut()
        .unwrap();
    member.remove("joined");
    member
        .get_mut("waiting")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("wait_source");
    let old: State = serde_json::from_value(snapshot).unwrap();
    let mut replay = State::default();
    for event in r.log {
        let wire = serde_json::to_value(event).unwrap();
        assert_ne!(wire["type"], "swarm_join_observed");
        apply(&mut replay, &serde_json::from_value(wire).unwrap()).unwrap();
    }
    assert_eq!(replay, old);
    let dashboard = serde_json::from_value(json!({"op":"dashboard"})).unwrap();
    let next = |state| serde_json::to_value(decide(state, &dashboard, "view", 7).outcome).unwrap();
    let view = next(&old);
    assert_eq!(view, next(&replay));
    let member = &view["dashboard"]["swarms"][0]["members"][0];
    assert!(member.get("joined").is_none());
    assert_eq!(member["waiting"]["wait_source"], "hooks");
}
