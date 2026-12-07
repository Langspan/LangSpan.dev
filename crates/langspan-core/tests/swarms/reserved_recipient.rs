use super::rebind::{AGY_SESSION, agy_attach, agy_roster};
use super::*;

const RESERVED: &str = "antigravity.reservation";

fn to(recipient: &str) -> Value {
    json!({"op":"send_message","workspace_id":"w","from":id(1),"to":recipient,
        "text":"Please reply with the word received.","paths":[]})
}

fn lead_joined() -> Run {
    let mut r = agy_roster();
    r.register(1, "w");
    r.ok(attach(1), 3, 1);
    r
}

fn sent_to(r: &Run) -> Value {
    let last = serde_json::to_value(r.log.last().unwrap()).unwrap();
    assert_eq!(last["type"], "message_sent", "{last}");
    last["message"]["to"].clone()
}

#[test]
fn a_message_to_the_reserved_id_reaches_the_session_bound_to_that_slot() {
    let mut r = lead_joined();
    r.ok(agy_attach(), 4, 2);
    r.ok(to(RESERVED), 5, 1);
    assert_eq!(
        sent_to(&r),
        json!({"kind":"session","session_id":AGY_SESSION})
    );
}

#[test]
fn before_the_slot_binds_a_message_to_the_reserved_id_is_refused_with_the_reason() {
    let mut r = lead_joined();
    let refusal = r.refuse(to(RESERVED));
    assert_eq!(refusal["code"], "recipient_not_found");
    assert_eq!(
        refusal["message"],
        "agy-2 hasn't joined the swarm yet: it joins at its first prompt. Send the message again once it has."
    );
}

#[test]
fn a_reserved_id_resolves_only_for_a_member_of_its_own_running_swarm() {
    let mut r = lead_joined();
    r.ok(agy_attach(), 4, 2);
    r.register(3, "w");
    let mut outsider = to(RESERVED);
    outsider["from"] = id(3).into();
    assert_eq!(r.refuse(outsider)["code"], "recipient_not_found");
    r.ok(json!({"op":"swarm_stop","swarm_id":"s1"}), 6, 1);
    assert_eq!(r.refuse(to(RESERVED))["code"], "recipient_not_found");
}

#[test]
fn another_swarms_reserved_id_never_resolves() {
    let mut r = lead_joined();
    r.ok(agy_attach(), 4, 2);
    r.workspace("other");
    let other_agy = "antigravity.0f1e2d3c-1536-43d6-a61a-3c7659e5cf60.w000000000002";
    r.ok(
        json!({"op":"swarm_start","swarm_id":"s2","workspace_id":"other","members":[
            {"name":"claude-1","host":"claude-code","session_id":"claude-code.other-lead","lead":true},
            {"name":"agy-2","host":"antigravity","session_id":"antigravity.other-reservation","lead":false}]}),
        5,
        1,
    );
    r.ok(
        json!({"op":"observe_swarm","swarm_id":"s2",
            "step":{"step":"started","member":"agy-2","pane_id":"%7","pid":7}}),
        6,
        1,
    );
    r.ok(
        json!({"op":"session_register","workspace_id":"other","session_id":other_agy}),
        7,
        1,
    );
    r.ok(
        json!({"op":"swarm_attach","swarm_id":"s2","member":"agy-2","pane_id":"%7",
            "session_id":other_agy,"join_event":"SessionStart"}),
        8,
        2,
    );
    let refusal = r.refuse(to("antigravity.other-reservation"));
    assert_eq!(refusal["code"], "recipient_not_found");
    assert_eq!(
        refusal["message"],
        "The recipient is not a session of this workspace; `langspan recap WORKSPACE` lists them"
    );
}

#[test]
fn the_lead_is_told_once_which_session_an_agy_member_joined_as() {
    let mut r = lead_joined();
    r.ok(agy_attach(), 4, 2);
    let notices = r.ok(brief(1), 5, 0)["briefing"]["swarm"]["notices"].clone();
    let texts: Vec<_> = notices
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n[1].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(texts, [format!("agy-2 joined as {AGY_SESSION}.")]);
    let member = r.ok(brief(1), 6, 0)["briefing"]["swarm"]["members"][1].clone();
    assert_eq!(member["session_id"], AGY_SESSION);
}
