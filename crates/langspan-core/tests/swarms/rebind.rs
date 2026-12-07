use super::*;

const AGY_SESSION: &str = "antigravity.577e1e33-1536-43d6-a61a-3c7659e5cf60.w000000000001";

fn agy_roster() -> Run {
    let mut r = Run::default();
    r.workspace("w");
    let mut command = start("s1", "w", 2);
    command["members"][1] = json!({"name":"agy-2","host":"antigravity",
        "session_id":"antigravity.reservation","lead":false});
    r.ok(command, 1, 1);
    let mut pane = started(2);
    pane["step"]["member"] = "agy-2".into();
    r.ok(pane, 2, 1);
    r.ok(
        json!({"op":"session_register","workspace_id":"w","session_id":AGY_SESSION}),
        2,
        1,
    );
    r
}

#[test]
fn unknown_swarm_host_is_refused() {
    let mut r = Run::default();
    r.workspace("w");
    let mut command = start("s1", "w", 1);
    let member = command.pointer_mut("/members/0").unwrap();
    *member.get_mut("host").unwrap() = "unknown".into();
    *member.get_mut("session_id").unwrap() = "unknown.reservation".into();
    let refusal = r.refuse(command);
    assert_eq!(refusal.get("code").unwrap(), "host_not_offered");
    assert_eq!(
        refusal.get("message").unwrap(),
        "Choose Claude Code, Codex or Antigravity for this swarm."
    );
}

fn agy_attach() -> Value {
    json!({"op":"swarm_attach","swarm_id":"s1","member":"agy-2","pane_id":"%2",
        "session_id":AGY_SESSION,"join_event":"SessionStart"})
}

/// The same attach from the first model call of a prompt: agy 1.5.25 can
/// start a swarm pane's conversation without a `SessionStart` (issue #1347).
fn agy_invocation() -> Value {
    let mut command = agy_attach();
    command["join_event"] = "PreInvocation".into();
    command
}

#[test]
fn agy_first_invocation_binds_and_records_its_own_event() {
    let mut r = agy_roster();
    let mut replay = r.state.clone();
    r.log.clear();
    let out = r.ok(agy_invocation(), 3, 2);
    let member = out.pointer("/swarm/members/1").unwrap();
    assert_eq!(member.get("session_id").unwrap(), AGY_SESSION);
    assert_eq!(member.get("state").unwrap(), "joined");
    let observed: Vec<_> = r
        .log
        .iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .filter(|event| event["type"] == "swarm_join_observed")
        .collect();
    assert_eq!(observed.len(), 1, "{observed:?}");
    assert_eq!(observed[0]["host_event"], "PreInvocation");
    for event in &r.log {
        apply(&mut replay, event).unwrap();
    }
    assert_eq!(replay, r.state);
}

#[test]
fn agy_later_invocation_of_the_bound_conversation_changes_nothing() {
    let mut r = agy_roster();
    r.ok(agy_invocation(), 3, 2);
    let before = r.state.clone();
    // A repeated delivery, or the conversation's next prompt, finds the
    // member joined: it neither rebinds nor delivers the brief again.
    r.refuse(agy_invocation());
    assert_eq!(before, r.state);
    // A start hook of the bound conversation still rejoins as before.
    r.ok(agy_attach(), 4, 0);
    assert_eq!(before, r.state);
}

#[test]
fn agy_later_conversation_never_binds_by_invocation() {
    let mut r = agy_roster();
    r.ok(agy_invocation(), 3, 2);
    r.ok(
        json!({"op":"session_register","workspace_id":"w","session_id":"antigravity.later"}),
        4,
        1,
    );
    let before = r.state.clone();
    let mut later = agy_invocation();
    later["session_id"] = "antigravity.later".into();
    r.refuse(later);
    assert_eq!(before, r.state);
}

#[test]
fn agy_invocation_of_another_member_or_pane_does_not_bind() {
    let mut r = agy_roster();
    let before = r.state.clone();
    // Refused for the member and pane, not merely for the hook's name.
    let refuse = |r: &mut Run, command: Value| {
        let refusal = r.refuse(command);
        let message = refusal["message"].as_str().unwrap();
        assert!(
            !message.starts_with("Joining agy requires its first"),
            "{message}"
        );
    };
    for (key, value) in [
        ("swarm_id", "other"),
        ("member", "claude-1"),
        ("member", "agy-3"),
        ("pane_id", "%3"),
    ] {
        let mut command = agy_invocation();
        command[key] = value.into();
        refuse(&mut r, command);
        assert_eq!(before, r.state);
    }
    for key in ["member", "pane_id"] {
        let mut command = agy_invocation();
        command.as_object_mut().unwrap().remove(key);
        refuse(&mut r, command);
        assert_eq!(before, r.state);
    }
}

#[test]
fn agy_other_hooks_do_not_bind() {
    let mut r = agy_roster();
    let before = r.state.clone();
    for event in [
        "PreToolUse",
        "PostToolUse",
        "PostInvocation",
        "Stop",
        "UserPromptSubmit",
        "",
    ] {
        let mut command = agy_attach();
        command["join_event"] = event.into();
        let refusal = r.refuse(command);
        assert_eq!(
            refusal["message"],
            "Joining agy requires its first SessionStart or PreInvocation hook.",
            "{event}"
        );
        assert_eq!(before, r.state, "{event}");
    }
}

#[test]
fn agy_unique_bind_records_the_conversation_and_replays() {
    let mut r = agy_roster();
    let mut replay = r.state.clone();
    r.log.clear();
    let out = r.ok(agy_attach(), 3, 2);
    let member = out.pointer("/swarm/members/1").unwrap();
    assert_eq!(member.get("session_id").unwrap(), AGY_SESSION);
    assert_eq!(member.get("state").unwrap(), "joined");
    r.ok(agy_attach(), 4, 0);
    for event in &r.log {
        apply(&mut replay, event).unwrap();
    }
    assert_eq!(replay, r.state);
    r.ok(
        json!({"op":"session_register","workspace_id":"w","session_id":"antigravity.later"}),
        4,
        1,
    );
    let mut later = agy_attach();
    *later.get_mut("session_id").unwrap() = "antigravity.later".into();
    r.refuse(later);
}

#[test]
fn agy_zero_matches_and_pane_mismatch_preserve_the_roster() {
    let mut r = agy_roster();
    let before = r.state.clone();
    for (key, value) in [
        ("swarm_id", "other"),
        ("member", "claude-1"),
        ("pane_id", "%3"),
    ] {
        let mut command = agy_attach();
        *command.get_mut(key).unwrap() = value.into();
        r.refuse(command);
        assert_eq!(before, r.state);
    }
    for key in ["member", "pane_id", "join_event"] {
        let mut command = agy_attach();
        command.as_object_mut().unwrap().remove(key);
        r.refuse(command);
    }
    r.register(1, "w");
    r.ok(attach(1), 4, 1);
}

#[test]
fn agy_ambiguous_match_leaves_both_reservations_unbound() {
    let mut r = agy_roster();
    let mut snapshot = serde_json::to_value(langspan_core::SnapshotRecord::of(&r.state)).unwrap();
    let members = snapshot
        .pointer_mut("/state/swarms/s1/members")
        .unwrap()
        .as_array_mut()
        .unwrap();
    let mut stale = members.get(1).unwrap().clone();
    *stale.get_mut("session_id").unwrap() = "antigravity.stale".into();
    members.push(stale);
    r.state = serde_json::from_value::<langspan_core::SnapshotRecord>(snapshot)
        .unwrap()
        .into_state();
    let before = r.state.clone();
    assert!(
        r.refuse(agy_attach())
            .get("message")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("ambiguous")
    );
    assert_eq!(before, r.state);
}

fn restart(n: usize, pane: &str) -> Value {
    json!({"op":"swarm_attach","swarm_id":"s1","session_id":id(n),"member":"claude-1","pane_id":pane})
}

fn joined() -> Run {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 2), 1, 1);
    r.ok(started(1), 2, 1);
    r.register(1, "w");
    r.ok(attach(1), 3, 1);
    r
}

#[test]
fn replacement_moves_tasks_once_and_retires_previous_sessions_after_replay() {
    let mut r = joined();
    r.ok(
        json!({"op":"task_add","session_id":id(1),"title":"Parser"}),
        3,
        1,
    );
    let claim = |n| json!({"op":"task_update","session_id":id(n),"task_id":"t1","action":"claim"});
    r.ok(claim(1), 3, 1);
    for n in [3, 4] {
        r.register(n, "w");
        r.ok(restart(n, "%1"), 4, 1);
        let event = serde_json::to_value(r.log.last().unwrap()).unwrap();
        assert_eq!(event["type"], "swarm_member_rebound");
        assert_eq!(event["to"], id(n));
        r.ok(restart(n, "%1"), 5, 0);
    }
    let mut replay = State::default();
    for event in &r.log {
        let stored = serde_json::to_vec(event).unwrap();
        apply(&mut replay, &serde_json::from_slice(&stored).unwrap()).unwrap();
    }
    assert_eq!(replay, r.state);
    r.state = replay;
    for old in [1, 3] {
        r.refuse(restart(old, "%1"));
        r.refuse(wait(old, Some("idle")));
        r.refuse(claim(old));
        let admission =
            json!({"op":"admit","session_id":id(old),"paths":["parser.rs"],"ttl_ms":1000});
        assert!(
            r.refuse(admission)["message"]
                .as_str()
                .unwrap()
                .contains("replaced")
        );
    }
    r.ok(json!({"op":"session_end","session_id":id(1)}), 6, 1);
    let tasks = r.ok(json!({"op":"task_list","session_id":id(4)}), 6, 0);
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(tasks["tasks"][0]["state"], "claimed");
    assert_eq!(tasks["tasks"][0]["owner"], id(4));
    r.ok(
        json!({"op":"admit","session_id":id(4),"paths":["parser.rs"],"ttl_ms":1000}),
        7,
        1,
    );
    assert_eq!(r.ok(brief(4), 7, 0)["briefing"]["swarm"]["lead"], id(4));
}

#[test]
fn requested_member_cannot_rebind_even_with_matching_pane_facts() {
    let mut r = joined();
    r.register(3, "w");
    let mut snapshot = serde_json::to_value(langspan_core::SnapshotRecord::of(&r.state)).unwrap();
    snapshot["state"]["swarms"]["s1"]["members"][0]["state"] = "requested".into();
    r.state = serde_json::from_value::<langspan_core::SnapshotRecord>(snapshot)
        .unwrap()
        .into_state();
    r.refuse(restart(3, "%1"));
}

#[test]
fn invalid_rebound_replay_preserves_the_entire_state() {
    let mut r = joined();
    r.register(3, "w");
    r.register(2, "w");
    let before = r.state.clone();
    let forged = json!({"type":"swarm_member_exited","swarm_id":"s1","member":"claude-1","reason":"session_ended"});
    assert!(apply(&mut r.state, &serde_json::from_value(forged).unwrap()).is_err());
    assert_eq!(r.state, before);
    let event = r.send(restart(3, "%1"), 4).events.remove(0);
    for (field, bad) in [("from", id(4)), ("to", id(2)), ("pane_id", "%9".into())] {
        let mut record = serde_json::to_value(&event).unwrap();
        record[field] = bad.into();
        let mut state = before.clone();
        assert!(apply(&mut state, &serde_json::from_value(record).unwrap()).is_err());
        assert_eq!(state, before);
    }
}

#[test]
fn pane_workspace_and_reserved_identity_must_agree() {
    let mut r = joined();
    r.workspace("other");
    r.register(2, "w");
    r.register(3, "other");
    r.register(4, "w");
    for (n, pane, reason) in [(3, "%1", "workspace"), (4, "%9", "pane")] {
        assert!(
            r.refuse(restart(n, pane))["message"]
                .as_str()
                .unwrap()
                .contains(reason)
        );
    }
    r.refuse(restart(1, "%9"));
    for extra in [json!({"headless":true}), json!({"parent":id(1)})] {
        let mut register = json!({"op":"session_register","workspace_id":"w","session_id":id(5)});
        register
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        r.ok(register, 4, 1);
        r.refuse(restart(5, "%1"));
    }
    r.refuse(restart(2, "%1"));
    r.ok(attach(2), 5, 1);
}

#[test]
fn resumed_process_rejoins_with_the_same_session_id() {
    let mut r = joined();
    let old = json!({"pid":8,"start_token":"before"});
    r.ok(
        json!({"op":"observe_session_liveness","session_id":id(1),"process":old,"status":"alive"}),
        3,
        1,
    );
    r.send(json!({"op":"session_end","session_id":id(1)}), 4);
    r.refuse(restart(1, "%1"));
    let resumed = json!({"type":"session_resumed","exited":old,"liveness":{"session_id":id(1),
        "process":{"pid":9,"start_token":"after"},"status":"alive","observed_at_ms":5,"generation":0}});
    apply(&mut r.state, &serde_json::from_value(resumed).unwrap()).unwrap();
    r.ok(restart(1, "%1"), 6, 1);
    r.ok(restart(1, "%1"), 7, 0);
    r.ok(
        json!({"op":"task_add","session_id":id(1),"title":"Resumed"}),
        8,
        1,
    );
}

#[test]
fn session_end_allows_replacement_but_a_reported_pane_exit_does_not() {
    let mut r = joined();
    r.send(json!({"op":"session_end","session_id":id(1)}), 4);
    r.register(3, "w");
    r.ok(restart(3, "%1"), 5, 1);
    r.ok(
        json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"exited","member":"claude-1"}}),
        6,
        1,
    );
    r.register(4, "w");
    r.refuse(restart(4, "%1"));
}

#[test]
fn rebinding_a_worker_withdraws_its_pending_exit_and_transfers_its_claim() {
    let mut r = joined();
    r.register(2, "w");
    r.ok(started(2), 3, 1);
    r.ok(attach(2), 3, 1);
    r.ok(
        json!({"op":"task_add","session_id":id(1),"title":"Parser"}),
        4,
        1,
    );
    r.ok(
        json!({"op":"task_update","session_id":id(2),"task_id":"t1","action":"claim"}),
        4,
        1,
    );
    r.send(json!({"op":"session_end","session_id":id(2)}), 5);
    assert_eq!(
        r.ok(brief(1), 5, 0)["briefing"]["swarm"]["notices"][0][1],
        "claude-2 left the swarm: its session ended."
    );
    r.register(3, "w");
    r.ok(json!({"op":"swarm_attach","swarm_id":"s1","member":"claude-2","pane_id":"%2","session_id":id(3)}), 6, 1);
    assert!(
        r.ok(brief(1), 6, 0)["briefing"]["swarm"]
            .get("notices")
            .is_none()
    );
    let tasks = r.ok(json!({"op":"task_list","session_id":id(3)}), 6, 0);
    assert_eq!(tasks["tasks"][0]["owner"], id(3));
    assert_eq!(tasks["tasks"][0]["state"], "claimed");
}
