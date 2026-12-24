//! Independent model of ADR 0063's ledger, exercised through wire commands.
use langspan_core::{State, apply, decide};
use proptest::prelude::*;
use serde_json::{Value, json};

const LEAD: &str = "claude-code.lead";
const WORKER: &str = "claude-code.worker";
const PEER: &str = "claude-code.peer";

fn send(state: &mut State, command: Value) -> (Value, usize) {
    let command = serde_json::from_value(command).unwrap();
    let decision = decide(state, &command, "request", 10);
    for event in &decision.events {
        apply(state, event).unwrap();
    }
    (
        serde_json::to_value(decision.outcome).unwrap(),
        decision.events.len(),
    )
}

fn setup() -> State {
    let mut state = State::default();
    let roster: Vec<_> = [LEAD, WORKER, PEER]
        .iter()
        .map(|id| json!({"name":id,"session_id":id,"host":"claude-code","lead":*id == LEAD}))
        .collect();
    for command in [
        json!({"op":"workspace_register","workspace_id":"w","root":"/work"}),
        json!({"op":"swarm_start","swarm_id":"s","workspace_id":"w","members":roster}),
    ] {
        assert_eq!(send(&mut state, command).1, 1);
    }
    for id in [LEAD, WORKER, PEER] {
        assert_eq!(
            send(
                &mut state,
                json!({"op":"session_register","session_id":id,"workspace_id":"w"})
            )
            .1,
            1
        );
        assert_eq!(
            send(
                &mut state,
                json!({"op":"swarm_attach","session_id":id,"swarm_id":"s"})
            )
            .1,
            1
        );
    }
    state
}

fn add(id: &str, title: &str) -> Value {
    json!({"op":"task_add","session_id":id,"title":title})
}

fn update(id: &str, action: &str) -> Value {
    json!({"op":"task_update","session_id":id,"task_id":"t1","action":action})
}

fn headless_swarm_with_task() -> State {
    let mut state = State::default();
    let register = |id: &str| json!({"op":"session_register","session_id":id,"workspace_id":"w","headless":true});
    let join = |id: &str| json!({"op":"swarm_headless","session_id":id});
    for command in [
        json!({"op":"workspace_register","workspace_id":"w","root":"/work"}),
        register(LEAD),
        register(WORKER),
        register(PEER),
        json!({"op":"swarm_headless","session_id":LEAD,"start":"s"}),
        join(WORKER),
        join(PEER),
        add(LEAD, "work"),
    ] {
        let (out, count) = send(&mut state, command);
        assert_eq!(count, 1, "{out}");
    }
    state
}

#[test]
fn headless_session_end_releases_the_owners_tasks_for_a_peer() {
    for owner in [LEAD, WORKER] {
        for blocked in [false, true] {
            let mut state = headless_swarm_with_task();
            assert_eq!(send(&mut state, update(owner, "claim")).1, 1);
            if blocked {
                let mut block = update(owner, "block");
                block["reason"] = json!("waiting");
                assert_eq!(send(&mut state, block).1, 1);
            }
            let end = json!({"op":"session_end","session_id":owner});
            assert_eq!(send(&mut state, end).1, 2);
            let (out, count) = send(&mut state, update(PEER, "claim"));
            assert_eq!(count, 1, "{owner} exited (blocked={blocked}): {out}");
            assert_eq!(out["tasks"][0]["owner"], PEER);
        }
    }
}

#[test]
fn headless_members_join_without_panes_and_compete_for_one_claim() {
    let mut state = headless_swarm_with_task();
    let (won, count) = send(&mut state, update(WORKER, "claim"));
    assert_eq!(count, 1);
    assert_eq!(won["tasks"][0]["owner"], WORKER);
    let brief = json!({"op":"brief","session_id":WORKER,"max_peers":4,"deliver":false});
    assert_eq!(
        send(&mut state, brief).0["briefing"]["tasks"][0]["task_id"],
        "t1"
    );
    let end = json!({"op":"swarm_end","swarm_id":"s","by":LEAD,"confirmed":false});
    assert_eq!(send(&mut state, end.clone()).0["code"], "invalid_swarm");
    let (lost, count) = send(&mut state, update(PEER, "claim"));
    assert_eq!(count, 0);
    assert_eq!(lost["code"], "invalid_task");
    let mut block = update(WORKER, "block");
    block["reason"] = json!("waiting");
    assert_eq!(send(&mut state, block).1, 1);
    assert_eq!(send(&mut state, end.clone()).0["code"], "invalid_swarm");
    assert_eq!(send(&mut state, update(WORKER, "release")).1, 1);
    assert_eq!(send(&mut state, update(PEER, "claim")).1, 1);
    let mut verify = update(PEER, "verify");
    verify["evidence"] = json!("passed");
    assert_eq!(send(&mut state, verify).1, 1);
    assert_eq!(send(&mut state, update(PEER, "done")).1, 0);
    assert_eq!(send(&mut state, update(LEAD, "done")).1, 1);
    let list = json!({"op":"task_list","session_id":WORKER});
    assert_eq!(send(&mut state, list).0["tasks"][0]["state"], "done");
    assert_eq!(
        send(&mut state, end).0["swarm"]["ended"]["reason"],
        "lead_ended"
    );
}

#[test]
fn ledger_limits_count_utf8_bytes_and_refuse_the_65th_task() {
    let mut state = setup();
    let title = "é".repeat(100);
    assert_eq!(send(&mut state, add(LEAD, &(title.clone() + "!"))).1, 0);
    for n in 1..=64 {
        let (out, count) = send(&mut state, add(LEAD, &title));
        assert_eq!(count, 1);
        assert_eq!(out["tasks"][0]["task_id"], format!("t{n}"));
    }
    assert_eq!(send(&mut state, add(LEAD, "overflow")).1, 0);
    assert_eq!(send(&mut state, update(WORKER, "claim")).1, 1);
    for (action, field, bytes) in [("block", "reason", 200), ("verify", "evidence", 400)] {
        let mut command = update(WORKER, action);
        for invalid in [None, Some(" ".into()), Some("é".repeat(bytes / 2) + "!")] {
            command[field] = json!(invalid);
            assert_eq!(send(&mut state, command.clone()).1, 0);
        }
        command[field] = json!("é".repeat(bytes / 2));
        assert_eq!(send(&mut state, command).1, 1);
        if action == "block" {
            assert_eq!(send(&mut state, update(LEAD, "claim")).1, 1);
        }
    }
}

#[test]
fn only_joined_members_of_a_running_swarm_access_the_ledger() {
    let mut state = setup();
    assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
    assert_eq!(
        send(
            &mut state,
            json!({"op":"observe_swarm","swarm_id":"s","step":{"step":"exited","member":WORKER}})
        )
        .1,
        1
    );
    for id in [WORKER, "outside", LEAD] {
        if id == LEAD {
            assert_eq!(
                send(&mut state, json!({"op":"swarm_stop","swarm_id":"s"})).1,
                1
            );
        }
        for command in [
            add(id, "other"),
            update(id, "claim"),
            json!({"op":"task_list","session_id":id}),
        ] {
            let (out, count) = send(&mut state, command);
            assert_eq!(count, 0);
            assert_eq!(out["code"], "not_swarm_member");
        }
    }
}

#[test]
fn listing_a_full_ledger_fits_bounded_pages_and_keeps_the_roster_small() {
    let mut state = setup();
    let title = "\u{1}".repeat(200);
    for n in 1..=64 {
        assert_eq!(send(&mut state, add(LEAD, &title)).1, 1);
        for action in ["claim", "verify"] {
            let mut command = update(WORKER, action);
            command["task_id"] = json!(format!("t{n}"));
            if action == "verify" {
                command["evidence"] = json!("\u{1}".repeat(400));
            }
            assert_eq!(send(&mut state, command).1, 1);
        }
    }
    let mut ids = Vec::new();
    let mut list = json!({"op":"task_list","session_id":PEER});
    for page in 1..=4 {
        let (out, count) = send(&mut state, list.clone());
        assert_eq!(count, 0);
        assert!(serde_json::to_vec(&out).unwrap().len() < 65_000);
        let tasks = out["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 16);
        ids.extend(
            tasks
                .iter()
                .map(|t| t["task_id"].as_str().unwrap().to_owned()),
        );
        if page < 4 {
            assert_eq!(out["next"], tasks.last().unwrap()["task_id"]);
            list["after"] = out["next"].clone();
        } else {
            assert!(out.get("next").is_none());
        }
    }
    assert_eq!(ids, (1..=64).map(|n| format!("t{n}")).collect::<Vec<_>>());
    let (dashboard, _) = send(&mut state, json!({"op":"dashboard"}));
    let roster = &dashboard["dashboard"]["swarms"][0];
    assert_eq!(roster["swarm_id"], "s");
    assert!(roster.get("ledger").is_none());
    let (stop, _) = send(&mut state, json!({"op":"swarm_stop","swarm_id":"s"}));
    assert_eq!(stop["swarm"]["stopped"], true);
    assert!(stop["swarm"].get("ledger").is_none());
    let stored = serde_json::to_value(&state).unwrap();
    assert_eq!(
        stored["swarms"]["s"]["ledger"].as_array().unwrap().len(),
        64
    );
}

#[test]
fn replay_refuses_forged_changes_atomically() {
    let mut state = setup();
    assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
    let before = state.clone();
    let change = json!({"type":"task_changed","swarm_id":"s","task_id":"t1","to":"claimed",
        "owner":WORKER,"evidence":null,"reason":null,"by":WORKER,"at_ms":10});
    for (field, value) in [
        ("owner", PEER),
        ("swarm_id", "other"),
        ("task_id", "t2"),
        ("evidence", "premature"),
    ] {
        let mut forged = change.clone();
        forged[field] = json!(value);
        assert!(apply(&mut state, &serde_json::from_value(forged).unwrap()).is_err());
        assert_eq!(state, before);
    }
}

#[test]
fn member_briefings_carry_owned_tasks_and_rejoins_add_open_tasks_under_the_cap() {
    let mut state = setup();
    let outside = "claude-code.outside";
    assert_eq!(
        send(
            &mut state,
            json!({"op":"session_register","session_id":outside,"workspace_id":"w"})
        )
        .1,
        1
    );
    for n in 1..=13 {
        assert_eq!(send(&mut state, add(LEAD, &format!("task {n}"))).1, 1);
    }
    let act = |state: &mut State, by: &str, id: &str, action: &str, extra: Value| {
        let mut cmd = json!({"op":"task_update","session_id":by,"task_id":id,"action":action});
        if let Some(obj) = extra.as_object() {
            for (k, v) in obj {
                cmd[k] = v.clone();
            }
        }
        assert_eq!(send(state, cmd).1, 1);
    };
    act(&mut state, LEAD, "t1", "claim", json!({}));
    act(&mut state, LEAD, "t2", "claim", json!({}));
    act(&mut state, LEAD, "t2", "block", json!({"reason":"waiting"}));
    act(&mut state, LEAD, "t3", "claim", json!({}));
    act(&mut state, LEAD, "t3", "verify", json!({"evidence":"ok"}));
    act(&mut state, LEAD, "t4", "claim", json!({}));
    act(&mut state, LEAD, "t4", "verify", json!({"evidence":"ok"}));
    act(&mut state, LEAD, "t4", "done", json!({}));
    act(&mut state, WORKER, "t5", "claim", json!({}));

    let task_ids = |outcome: &Value| -> Vec<String> {
        outcome["briefing"]["tasks"]
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|t| t["task_id"].as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };

    let (out, _) = send(
        &mut state,
        json!({"op":"brief","session_id":outside,"max_peers":4,"deliver":false,"recent":true}),
    );
    assert!(out["briefing"].get("tasks").is_none());
    assert!(out["briefing"].get("omitted_tasks").is_none());

    let prompt_brief = json!({
        "op": "brief",
        "session_id": LEAD,
        "max_peers": 4,
        "deliver": true,
        "changes_only": true,
    });
    let (first, _) = send(&mut state, prompt_brief.clone());
    assert_eq!(first["briefing"]["changed"], true);
    assert_eq!(task_ids(&first), ["t1", "t2", "t3"]);
    assert!(first["briefing"].get("omitted_tasks").is_none());

    let (repeat, _) = send(&mut state, prompt_brief.clone());
    assert_eq!(repeat["briefing"]["changed"], false);
    assert!(repeat["briefing"].get("tasks").is_none());

    act(&mut state, LEAD, "t2", "claim", json!({}));
    let (changed, _) = send(&mut state, prompt_brief.clone());
    assert_eq!(changed["briefing"]["changed"], true);
    assert_eq!(task_ids(&changed), ["t2"]);

    apply(&mut state, &langspan_core::Event::Booted { generation: 2 }).unwrap();
    assert_eq!(
        send(
            &mut state,
            json!({"op":"session_register","session_id":LEAD,"workspace_id":"w"})
        )
        .1,
        1
    );
    assert_eq!(
        send(
            &mut state,
            json!({"op":"swarm_attach","session_id":LEAD,"swarm_id":"s"})
        )
        .1,
        0
    );
    let (rejoin, _) = send(
        &mut state,
        json!({"op":"brief","session_id":LEAD,"max_peers":4,"deliver":true,"recent":true}),
    );
    assert_eq!(rejoin["briefing"]["changed"], true);
    assert_eq!(
        task_ids(&rejoin),
        ["t1", "t2", "t3", "t6", "t7", "t8", "t9", "t10"]
    );
    assert_eq!(rejoin["briefing"]["omitted_tasks"], 3);

    assert_eq!(
        send(&mut state, json!({"op":"swarm_stop","swarm_id":"s"})).1,
        1
    );
    let (after_stop, _) = send(
        &mut state,
        json!({"op":"brief","session_id":LEAD,"max_peers":4,"deliver":false,"recent":true}),
    );
    assert!(after_stop["briefing"].get("tasks").is_none());
}

fn verify(id: &str) -> Value {
    let mut command = update(id, "verify");
    command["evidence"] = json!("late result");
    command
}

fn task(state: &mut State) -> Value {
    send(state, json!({"op":"task_list","session_id":PEER})).0["tasks"][0].clone()
}

#[test]
fn a_late_verify_after_a_lead_reopen_is_accepted_while_nobody_claimed_since() {
    let mut state = setup();
    assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
    assert_eq!(send(&mut state, update(WORKER, "claim")).1, 1);
    assert_eq!(send(&mut state, update(LEAD, "reopen")).1, 1);
    assert_eq!(send(&mut state, verify(PEER)).1, 0, "only the former owner");
    let (out, count) = send(&mut state, verify(WORKER));
    assert_eq!(count, 1, "{out}");
    let task = task(&mut state);
    assert_eq!(task["state"], "verified");
    assert_eq!(task["owner"], WORKER);
    assert_eq!(task["evidence"], "late result");

    assert_eq!(send(&mut state, add(LEAD, "released by its owner")).1, 1);
    let second = |mut c: Value| {
        c["task_id"] = json!("t2");
        c
    };
    assert_eq!(send(&mut state, second(update(WORKER, "claim"))).1, 1);
    assert_eq!(send(&mut state, second(update(WORKER, "release"))).1, 1);
    assert_eq!(send(&mut state, second(verify(WORKER))).1, 0);
}

#[test]
fn a_late_verify_after_a_successor_claimed_is_refused_naming_the_successor() {
    let mut state = setup();
    assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
    assert_eq!(send(&mut state, update(WORKER, "claim")).1, 1);
    assert_eq!(send(&mut state, update(LEAD, "reopen")).1, 1);
    assert_eq!(send(&mut state, update(PEER, "claim")).1, 1);
    for step in ["claimed", "verified", "done"] {
        match step {
            "verified" => assert_eq!(send(&mut state, verify(PEER)).1, 1),
            "done" => assert_eq!(send(&mut state, update(LEAD, "done")).1, 1),
            _ => {}
        }
        let (out, count) = send(&mut state, verify(WORKER));
        assert_eq!(count, 0, "{step}: {out}");
        assert_eq!(out["code"], "invalid_task");
        let message = out["message"].as_str().unwrap();
        assert!(message.contains(PEER), "{step}: {message}");
        assert_eq!(task(&mut state)["owner"], PEER);
    }
    assert_eq!(send(&mut state, update(LEAD, "reopen")).1, 1);
    assert_eq!(send(&mut state, verify(WORKER)).1, 0);
}

#[test]
fn a_late_verify_after_an_intervening_claim_and_release_is_refused_naming_it() {
    let mut state = setup();
    assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
    assert_eq!(send(&mut state, update(WORKER, "claim")).1, 1);
    assert_eq!(send(&mut state, update(LEAD, "reopen")).1, 1);
    assert_eq!(send(&mut state, update(PEER, "claim")).1, 1);
    assert_eq!(send(&mut state, update(PEER, "release")).1, 1);
    let (out, count) = send(&mut state, verify(WORKER));
    assert_eq!(count, 0, "{out}");
    assert_eq!(out["code"], "invalid_task");
    assert_eq!(
        out["message"],
        format!(
            "refused: t1 was claimed by {PEER} after your claim and released; claim it again to verify"
        )
    );
    let task = task(&mut state);
    assert_eq!(task["state"], "open");
    assert!(task["owner"].is_null());
    assert_eq!(send(&mut state, update(WORKER, "claim")).1, 1);
    assert_eq!(send(&mut state, verify(WORKER)).1, 1);
}

#[test]
fn reopening_a_done_task_rejects_its_result_and_opens_no_late_verify() {
    let mut state = setup();
    assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
    assert_eq!(send(&mut state, update(WORKER, "claim")).1, 1);
    assert_eq!(send(&mut state, verify(WORKER)).1, 1);
    assert_eq!(send(&mut state, update(LEAD, "done")).1, 1);
    assert_eq!(send(&mut state, update(LEAD, "reopen")).1, 1);
    let (out, count) = send(&mut state, verify(WORKER));
    assert_eq!(count, 0, "{out}");
    assert_eq!(out["code"], "invalid_task");
    assert_eq!(task(&mut state)["state"], "open");

    assert_eq!(send(&mut state, add(LEAD, "verified then reopened")).1, 1);
    let second = |mut c: Value| {
        c["task_id"] = json!("t2");
        c
    };
    assert_eq!(send(&mut state, second(update(WORKER, "claim"))).1, 1);
    assert_eq!(send(&mut state, second(update(LEAD, "reopen"))).1, 1);
    assert_eq!(send(&mut state, second(verify(WORKER))).1, 1);
    assert_eq!(send(&mut state, second(update(LEAD, "reopen"))).1, 1);
    assert_eq!(send(&mut state, second(verify(WORKER))).1, 0);
}

#[test]
fn only_a_refusal_caused_by_another_claim_names_its_holder() {
    let mut state = setup();
    assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
    assert_eq!(send(&mut state, update(PEER, "claim")).1, 1);
    let named = |state: &mut State, command: Value| {
        let (out, count) = send(state, command);
        assert_eq!(count, 0, "{out}");
        out["message"].as_str().unwrap().to_owned()
    };
    assert!(named(&mut state, verify(WORKER)).contains(PEER));
    assert!(!named(&mut state, update(WORKER, "done")).contains(PEER));
    assert!(!named(&mut state, update(WORKER, "reopen")).contains(PEER));
    assert_eq!(send(&mut state, verify(PEER)).1, 1);
    assert_eq!(send(&mut state, update(LEAD, "done")).1, 1);
    assert_eq!(
        named(&mut state, verify(WORKER)),
        format!("This member cannot make that change: {PEER} completed task t1.")
    );
    assert!(!named(&mut state, update(WORKER, "done")).contains(PEER));
}

#[test]
fn replaying_an_intervening_claim_and_release_reaches_the_same_refusal() {
    let base = setup();
    let mut live = base.clone();
    let mut log = Vec::new();
    for command in [
        add(LEAD, "work"),
        update(WORKER, "claim"),
        update(LEAD, "reopen"),
        update(PEER, "claim"),
        update(PEER, "release"),
    ] {
        let command = serde_json::from_value(command).unwrap();
        let decision = decide(&live, &command, "request", 10);
        for event in &decision.events {
            apply(&mut live, event).unwrap();
        }
        log.extend(decision.events);
    }
    assert_eq!(log.len(), 5);
    let mut replayed = base.clone();
    for event in &log {
        apply(&mut replayed, event).unwrap();
    }
    assert_eq!(replayed, live);
    let mut restored: State = serde_json::from_value(serde_json::to_value(&live).unwrap()).unwrap();
    assert_eq!(restored, live);
    for state in [&mut live, &mut replayed, &mut restored] {
        let (out, count) = send(state, verify(WORKER));
        assert_eq!(count, 0);
        assert!(out["message"].as_str().unwrap().contains(PEER), "{out}");
    }
    let late_across_a_later_claim = json!({"type":"task_changed","swarm_id":"s","task_id":"t1","to":"verified",
        "owner":WORKER,"evidence":"late result","reason":null,"by":WORKER,"at_ms":10});
    let before = replayed.clone();
    assert!(
        apply(
            &mut replayed,
            &serde_json::from_value(late_across_a_later_claim).unwrap()
        )
        .is_err()
    );
    assert_eq!(replayed, before);
}

#[test]
fn replaying_the_event_log_reaches_the_same_ledger_after_a_late_verify() {
    let base = setup();
    let mut live = base.clone();
    let mut log = Vec::new();
    let late = verify(WORKER);
    for command in [
        add(LEAD, "work"),
        update(WORKER, "claim"),
        update(LEAD, "reopen"),
        late.clone(),
        update(LEAD, "reopen"),
        update(PEER, "claim"),
    ] {
        let command = serde_json::from_value(command).unwrap();
        let decision = decide(&live, &command, "request", 10);
        for event in &decision.events {
            apply(&mut live, event).unwrap();
        }
        log.extend(decision.events);
    }
    assert_eq!(log.len(), 6, "the late verify must be recorded");
    let mut replayed = base.clone();
    for event in &log {
        apply(&mut replayed, event).unwrap();
    }
    assert_eq!(replayed, live);
    let restored: State = serde_json::from_value(serde_json::to_value(&live).unwrap()).unwrap();
    assert_eq!(restored, live);
    assert_eq!(send(&mut live, late.clone()).1, 0);
    assert_eq!(send(&mut replayed, late).1, 0);

    let mut forged_by_a_session_that_never_held_it = serde_json::to_value(&log[3]).unwrap();
    let forged = &mut forged_by_a_session_that_never_held_it;
    assert_eq!(forged["to"], "verified");
    forged["by"] = json!(PEER);
    forged["owner"] = json!(PEER);
    let mut other = base.clone();
    for event in &log[..3] {
        apply(&mut other, event).unwrap();
    }
    let before = other.clone();
    assert!(
        apply(
            &mut other,
            &serde_json::from_value(forged_by_a_session_that_never_held_it).unwrap()
        )
        .is_err()
    );
    assert_eq!(other, before);
}

proptest! {
    #[test]
    fn commands_follow_the_table(steps in prop::collection::vec((0usize..3, 0usize..6), 0..64)) {
        let mut state = setup();
        assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
        let mut status = "open";
        let mut owner: Option<&str> = None;
        let mut epoch = 0u64;
        let mut last_claimer: Option<&str> = None;
        let mut lapsed =std::collections::BTreeMap::<&str, u64>::new();
        let prefix = [(1,0),(1,2),(1,3),(0,3),(0,5)];
        for (actor, op) in prefix.into_iter().chain(steps) {
            let id = [LEAD,WORKER,PEER][actor];
            let action = ["claim","block","verify","done","release","reopen"][op];
            let mut command = update(id, action);
            if action == "verify" { command["evidence"] = json!("checks passed"); }
            if action == "block" { command["reason"] = json!("waiting"); }
            let controls = id == LEAD || owner == Some(id);
            let target = match (status, action) {
                ("open", "claim") => Some("claimed"),
                ("blocked", "claim") if controls => Some("claimed"),
                ("claimed", "block") if controls => Some("blocked"),
                ("claimed", "verify") if controls => Some("verified"),
                ("open", "verify") if lapsed.get(id) == Some(&epoch) => Some("verified"),
                ("verified", "done") if id == LEAD => Some("done"),
                ("claimed" | "blocked", "release") if controls => Some("open"),
                (_, "reopen") if id == LEAD => Some("open"),
                _ => None,
            };
            let (reply, count) = send(&mut state, command);
            prop_assert_eq!(reply["type"] == "task_ledger", target.is_some(), "{} {} {}", id, status, action);
            prop_assert_eq!(count, usize::from(target.is_some_and(|next| next != status)));
            let message = reply["message"].as_str().unwrap_or_default();
            let refused_for_another_claim = matches!(
                (status, action),
                ("claimed" | "blocked", "claim" | "block" | "verify" | "release")
                    | ("verified" | "done", "verify")
            );
            if let Some(holder) = owner.filter(|o| target.is_none() && *o != id && id != LEAD) {
                prop_assert_eq!(message.contains(holder), refused_for_another_claim, "{} {} {}: {}", id, status, action, message);
                prop_assert_eq!(message.contains("completed"), refused_for_another_claim && status == "done", "{}", message);
            }
            if target.is_none() && status == "open" && action == "verify"
                && lapsed.get(id).is_some_and(|e| *e < epoch)
            {
                prop_assert!(message.contains(last_claimer.unwrap()), "{} stale verify: {}", id, message);
            }
            if let Some(next) = target {
                match (status, next) {
                    ("open", "claimed" | "verified") => owner = Some(id),
                    (_, "open") if status != "open" => {
                        let old = owner.take().unwrap();
                        if old != id && matches!(status, "claimed" | "blocked") {
                            lapsed.insert(old, epoch);
                        } else {
                            lapsed.remove(old);
                        }
                    }
                    _ => {}
                }
                if next == "claimed" && status != "claimed" {
                    epoch += 1;
                    last_claimer = owner;
                }
                status = next;
            }
            let (list, count) = send(&mut state, json!({"op":"task_list","session_id":PEER}));
            prop_assert_eq!(count, 0);
            let task = &list["tasks"][0];
            prop_assert_eq!(task["state"].as_str(), Some(status));
            prop_assert_eq!(task["owner"].as_str(), owner);
            prop_assert_eq!(task["evidence"].as_str(), matches!(status, "verified" | "done").then_some("checks passed"));
            prop_assert_eq!(task["reason"].as_str(), (status == "blocked").then_some("waiting"));
        }
    }
}
