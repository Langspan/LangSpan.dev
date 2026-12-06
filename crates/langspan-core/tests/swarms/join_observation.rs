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
