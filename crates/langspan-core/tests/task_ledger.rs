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
    // t1: claimed by LEAD; t2: blocked by LEAD; t3: verified by LEAD;
    // t4: done by LEAD (excluded); t5: claimed by WORKER (excluded for LEAD);
    // t6..=t13: 8 open tasks (shown only on start/rejoin, capped at 8 total).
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

    // A session outside the swarm sees no ledger tasks at all.
    let (out, _) = send(
        &mut state,
        json!({"op":"brief","session_id":outside,"max_peers":4,"deliver":false,"recent":true}),
    );
    assert!(out["briefing"].get("tasks").is_none());
    assert!(out["briefing"].get("omitted_tasks").is_none());

    // Continuing turn (`recent: false, changes_only: true`): LEAD sees only its
    // own unfinished tasks (t1, t2, t3), never done, worker-owned or open ones.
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

    // An unchanged continuing turn does not repeat those tasks.
    let (repeat, _) = send(&mut state, prompt_brief.clone());
    assert_eq!(repeat["briefing"]["changed"], false);
    assert!(repeat["briefing"].get("tasks").is_none());

    // Changing one owned task makes it news again.
    act(&mut state, LEAD, "t2", "claim", json!({}));
    let (changed, _) = send(&mut state, prompt_brief.clone());
    assert_eq!(changed["briefing"]["changed"], true);
    assert_eq!(task_ids(&changed), ["t2"]);

    // Rejoining after a restart (`recent: true, changes_only: false`, across a
    // daemon boot generation) returns owned unfinished tasks first, then open
    // tasks, capped at 8 with the rest counted in `omitted_tasks`.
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

    // Stopping the swarm removes ledger tasks from briefings.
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

proptest! {
    #[test]
    fn commands_follow_the_table(steps in prop::collection::vec((0usize..3, 0usize..6), 0..64)) {
        let mut state = setup();
        assert_eq!(send(&mut state, add(LEAD, "work")).1, 1);
        let mut status = "open";
        let mut owner = None;
        // Exercise completion by both roles on every run, then explore arbitrary interleavings.
        let prefix = [(1,0),(1,2),(1,3),(0,3),(0,5)];
        for (actor, op) in prefix.into_iter().chain(steps) {
            let id = [LEAD,WORKER,PEER][actor];
            let action = ["claim","block","verify","done","release","reopen"][op];
            let mut command = update(id, action);
            if action == "verify" { command["evidence"] = json!("checks passed"); }
            if action == "block" { command["reason"] = json!("waiting"); }
            let controls = id == LEAD || owner == Some(id);
            let target = match (status, action) {
                ("open", "claim") => { owner = Some(id); Some("claimed") },
                ("blocked", "claim") if controls => Some("claimed"),
                ("claimed", "block") if controls => Some("blocked"),
                ("claimed", "verify") if controls => Some("verified"),
                ("verified", "done") if id == LEAD => Some("done"),
                ("claimed" | "blocked", "release") if controls => Some("open"),
                (_, "reopen") if id == LEAD => Some("open"),
                _ => None,
            };
            let (reply, count) = send(&mut state, command);
            prop_assert_eq!(reply["type"] == "task_ledger", target.is_some(), "{} {} {}", id, status, action);
            prop_assert_eq!(count, usize::from(target.is_some_and(|next| next != status)));
            if let Some(next) = target { status = next; }
            if status == "open" { owner = None; }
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
