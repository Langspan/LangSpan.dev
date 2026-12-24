use super::*;

fn register(r: &mut Run, n: usize, workspace: &str) {
    r.ok(
        json!({"op":"session_register","workspace_id":workspace,"session_id":id(n),"headless":true}),
        0,
        1,
    );
}

fn join(n: usize) -> Value {
    json!({"op":"swarm_headless","session_id":id(n)})
}

#[test]
fn headless_members_obey_both_caps_and_only_join_in_their_workspace() {
    let mut r = Run::default();
    r.workspace("w");
    r.workspace("other");
    register(&mut r, 1, "w");
    let start = json!({"op":"swarm_headless","session_id":id(1),"start":"s1"});
    let roster = r.ok(start.clone(), 1, 1);
    assert_eq!(roster["swarm"]["headless"], true);
    assert!(roster["swarm"].get("terminal").is_none());
    r.refuse(start);
    r.register(18, "w");
    r.refuse(join(18));
    register(&mut r, 19, "other");
    r.refuse(join(19));
    r.refuse(started(1));
    for n in 2..=17 {
        register(&mut r, n, "w");
        if n > 4 {
            r.refuse(join(n));
            r.send(json!({"op":"session_end","session_id":id(n-3)}), 2);
            r.refuse(join(n - 3));
        }
        if n <= 16 {
            r.ok(join(n), 3, 1);
            r.ok(join(n), 4, 0);
        } else {
            r.refuse(join(n));
        }
    }
}

#[test]
fn headless_session_with_empty_host_prefix_uses_default_host() {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(
        json!({"op":"session_register","workspace_id":"w","session_id":".lead","headless":true}),
        0,
        1,
    );
    let roster = r.ok(
        json!({"op":"swarm_headless","session_id":".lead","start":"s"}),
        1,
        1,
    );
    assert_eq!(roster["swarm"]["members"][0]["host"], "agent");
}

#[test]
fn legacy_start_event_replays_as_a_tmux_reservation() {
    let mut r = Run::default();
    r.workspace("work");
    let event = serde_json::from_str(include_str!(
        "../../../../../fixtures/swarm-started-event-v10.json"
    ))
    .unwrap();
    apply(&mut r.state, &event).unwrap();
    register(&mut r, 2, "work");
    r.refuse(join(2));
    let roster = r.ok(json!({"op":"swarm_get","workspace_id":"work"}), 1, 0);
    assert!(roster["swarm"].get("headless").is_none());
    assert_eq!(roster["swarm"]["members"][0]["state"], "reserved");
}
