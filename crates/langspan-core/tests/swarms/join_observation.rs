use super::*;

#[test]
fn join_observation_keeps_each_hosts_session_start_time() {
    let mut r = Run::default();
    r.workspace("w");
    let mut roster = start("s1", "w", 2);
    roster["members"][1] =
        json!({"name":"codex-2","host":"codex","session_id":"codex.reserved","lead":false});
    r.ok(roster, 1, 1);
    r.register(1, "w");
    let mut claude = attach(1);
    claude["join_event"] = "SessionStart".into();
    r.ok(claude.clone(), 12, 2);
    r.ok(claude, 16, 0);
    let mut pane = started(2);
    pane["step"]["member"] = "codex-2".into();
    r.ok(pane, 20, 1);
    r.ok(
        json!({"op":"session_register","session_id":"codex.native","workspace_id":"w"}),
        21,
        1,
    );
    let codex = json!({"op":"swarm_attach","session_id":"codex.native","swarm_id":"s1","member":"codex-2","pane_id":"%2","join_event":"SessionStart"});
    let decision = r.ok(codex.clone(), 24, 2);
    r.ok(codex, 30, 0);
    let generation = r.state.generation();
    let view = r.dashboard(31);
    for (member, at_ms) in [12, 24].into_iter().enumerate() {
        assert_eq!(
            view["swarms"][0]["members"][member]["joined"],
            json!({"at":{"at_ms":at_ms,"generation":generation},"event":"SessionStart"})
        );
    }
    let mut replay = State::default();
    for event in &r.log {
        apply(&mut replay, event).unwrap();
    }
    assert_eq!(r.state, replay);
    let get = serde_json::from_value(json!({"op":"swarm_get","workspace_id":"w"})).unwrap();
    let replayed = serde_json::to_value(decide(&replay, &get, "view", 31).outcome).unwrap();
    assert_eq!(replayed, decision);
}

#[test]
fn four_waiting_members_with_join_observations_fit_the_dashboard() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 1), 0, 1);
    let socket = format!("/tmp/{}/server", "a".repeat(65));
    r.ok(json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"opened","terminal":{
        "socket_path":socket,"window_id":"@1","control_pane":"%0","target":{"kind":"enclosing","session_id":"$1"}
    }}}), 1, 1);
    for n in 1..=4 {
        if n > 1 {
            r.ok(add(1, n), 2, 1);
        }
        r.register(n, "w");
        r.ok(started(n), 3, 1);
        let mut hook = attach(n);
        hook["join_event"] = "SessionStart".into();
        r.ok(hook, 4, 2);
        r.ok(wait(n, Some("idle")), 5, 1);
    }
    let dashboard = r.dashboard(6);
    assert_eq!(dashboard["swarms"].as_array().map(Vec::len), Some(1));
    let members = dashboard["swarms"][0]["members"].as_array().unwrap();
    assert_eq!(members.len(), 4);
    assert!(
        members
            .iter()
            .all(|m| m["joined"]["at"]["at_ms"] == 4 && m["waiting"]["wait_source"] == "hooks")
    );
    assert!(serde_json::to_vec(&dashboard["swarms"]).unwrap().len() <= 3072);
}
