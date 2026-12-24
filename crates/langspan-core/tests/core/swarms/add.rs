use super::*;

fn lead_only() -> Run {
    let mut r = Run::default();
    r.workspace("w");
    r.ok(start("s1", "w", 1), 0, 1);
    r.register(1, "w");
    r.ok(attach(1), 0, 1);
    r
}

#[test]
fn fourth_add_from_a_lead_only_start_would_be_the_fifth_live_member() {
    let mut r = lead_only();
    for n in 2..=4 {
        r.ok(add(1, n), 5, 1);
    }
    let reason = r.refuse(add(1, 5));
    assert!(
        reason["message"]
            .as_str()
            .unwrap()
            .contains("four live members")
    );
    r.ok(started(2), 6, 1);
    r.register(2, "w");
    r.ok(attach(2), 7, 1);
    assert_eq!(r.refuse(add(1, 5)), reason);
}

#[test]
fn exits_free_live_slots_but_member_seventeen_hits_the_lifetime_cap() {
    let mut r = lead_only();
    for n in 2..=16 {
        let added = r.ok(add(1, n), 5, 1);
        assert_eq!(added["swarm"]["members"].as_array().unwrap().len(), n);
        if n < 16 {
            r.ok(json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"exited","member":format!("claude-{n}")}}), 6, 1);
        }
    }
    let reason = r.refuse(add(1, 17));
    assert!(
        reason["message"]
            .as_str()
            .unwrap()
            .contains("has had 16 members")
    );
    let dashboard = r.dashboard(7);
    let view = &dashboard["swarms"][0];
    assert_eq!(view["members"].as_array().unwrap().len(), 2);
    assert_eq!(view["left"].as_array().unwrap().len(), 14);
    assert_eq!(
        r.ok(brief(1), 7, 0)["briefing"]["swarm"]["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn unopened_request_expires_once_and_rejects_late_start_and_join() {
    let mut r = lead_only();
    for n in 2..=4 {
        r.ok(add(1, n), 100, 1);
    }
    r.ok(started(2), 101, 1);
    assert!(langspan_core::expiry_events(&r.state, 30_099).is_empty());
    let events = langspan_core::expiry_events(&r.state, 30_100);
    assert_eq!(events.len(), 2);
    for event in events {
        apply(&mut r.state, &event).unwrap();
    }
    let dashboard = r.dashboard(30_101);
    let members = &dashboard["swarms"][0]["members"];
    assert_eq!(members[1]["state"], "started");
    assert_eq!(members[2]["state"], "unstarted");
    assert_eq!(members[2]["unstarted_reason"], "not_opened");
    assert!(langspan_core::expiry_events(&r.state, 31_000).is_empty());
    r.refuse(started(3));
    r.register(3, "w");
    r.refuse(attach(3));
    r.ok(add(1, 5), 31_000, 1);
}

#[test]
fn stopping_after_an_add_clears_the_new_members_wait() {
    let mut r = lead_only();
    r.ok(add(1, 2), 1, 1);
    r.ok(started(2), 2, 1);
    r.register(2, "w");
    r.ok(attach(2), 3, 1);
    r.ok(wait(2, Some("permission")), 4, 1);
    assert_eq!(r.first(4)["session_id"], id(2));
    let stopped = r.ok(json!({"op":"swarm_stop","swarm_id":"s1"}), 5, 1);
    assert!(stopped["swarm"]["members"][1]["waiting"].is_null());
}

#[test]
fn the_last_unopened_request_expiring_ends_the_run_once() {
    let mut r = lead_only();
    r.ok(add(1, 2), 1, 1);
    r.send(json!({"op":"session_end","session_id":id(1)}), 2);
    let events = langspan_core::expiry_events(&r.state, 30_001);
    assert!(matches!(
        events.as_slice(),
        [Event::SwarmMemberUnstarted { .. }, Event::SwarmEnded { .. }]
    ));
    for event in &events {
        apply(&mut r.state, event).unwrap();
    }
    assert_eq!(
        r.dashboard(30_002)["swarms"][0]["ended"]["reason"],
        "all_left"
    );
    assert!(langspan_core::expiry_events(&r.state, 30_003).is_empty());
}
