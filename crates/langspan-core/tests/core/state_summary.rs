use langspan_core::{
    AgentState, ClockAnchor, Command, Outcome, RecordedEvent, State, TodayQuery, TodayWindow,
    decide, state_summary,
};
use proptest::prelude::*;
use serde_json::{Value, json};

fn query(events: &[RecordedEvent], from_ms: u64) -> TodayQuery<'_> {
    TodayQuery {
        workspace_id: None,
        events,
        window: TodayWindow {
            from_ms,
            to_ms: 10000,
        },
        now_ms: 5000,
        anchor: Some(ClockAnchor {
            generation: 2,
            clock_ms: 0,
            wall_ms: 0,
        }),
        earlier: false,
        retained_from_ms: None,
    }
}

proptest! {
    #[test]
    fn retries_belong_to_the_window_of_the_first_refusal(retries in 1..20usize) {
        let mut refusal: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/write-refused-event-v10.json"
        )).unwrap();
        refusal["peer_session_id"] = json!("holder");
        let events: Vec<_> = (0..=retries).map(|i| {
            refusal["at_ms"] = json!(5000 + i);
            RecordedEvent { seq: i as u64 + 1, event: serde_json::from_value(refusal.clone()).unwrap() }
        }).collect();
        let count = |from| state_summary(&State::default(), None, &query(&events, from), &Default::default()).collisions_avoided_today;
        prop_assert_eq!(count(5000), 1);
        prop_assert_eq!(count(5001), 0);
    }

    #[test]
    fn summary_partitions_local_dashboard_sessions(cases in prop::collection::vec((0u8..6,0u8..5,any::<bool>()), 1..12)) {
        let mut data = serde_json::to_value(State::default()).unwrap();
        data["generation"] = json!(2);
        let mut members = Vec::new();
        let mut queue = Vec::new();
        for (i,&(kind,wait,queued)) in cases.iter().enumerate() {
            let id = format!("s{i}");
            data["sessions"][&id] = json!({"session_id":id,"workspace_id":"w","generation":if kind==0 {1} else {2}});
            if kind != 1 {
                data["activity"][&id] = json!({"session_id":id,"generation":2,"last_ms":5000,"ended":kind==2});
            }
            if kind==3 {
                data["session_liveness"][&id] = json!({"session_id":id,"process":{"pid":1,"start_token":"test"},"status":"exited","generation":2,"observed_at_ms":5000});
            }
            if kind==4 {
                data["leases"][&id] = json!({"session_id":id,"workspace_id":"w","lease_id":id,"paths":[id],"generation":2,"expires_at_ms":9999,"status":"active"});
            }
            if wait>0 {
                let kind=["permission","question","idle","not_joined"][usize::from(wait-1)];
                members.push(json!({"name":id,"host":"codex","session_id":id,"lead":false,"state":"joined","waiting":{"kind":kind,"since":{"generation":2,"at_ms":0}}}));
            }
            if queued {
                queue.push(json!({"session_id":id,"workspace_id":"w","onto":"main","ticket":id,"generation":2,"joined_ms":0,"deadline_ms":9999,"seen_until_ms":9999}));
            }
        }
        data["swarms"]["crew"]=json!({"swarm_id":"crew","workspace_id":"w","members":members,"started":{"generation":2,"at_ms":0},"stopped":false});
        data["turn_queues"]["target"]=json!(queue);
        let state:State=serde_json::from_value(data).unwrap();
        let Outcome::Dashboard{dashboard}=decide(&state,&Command::Dashboard,"read",5000).outcome else { panic!("missing dashboard") };
        let mut buckets=[0;5];
        for row in dashboard.agents {
            let id=row.session_id.unwrap();
            let i:usize=id.strip_prefix('s').unwrap().parse().unwrap();
            let (_,wait,queued)=cases[i];
            buckets[match row.state {
                AgentState::EarlierRun=>continue,
                AgentState::Ended|AgentState::Exited=>3,
                _ if matches!(wait,1|2)=>2,
                _ if queued=>1,
                AgentState::Editing|AgentState::Active=>0,
                AgentState::Idle=>4,
                other=>panic!("unexpected local state {other:?}")
            }]+=1;
        }
        let s=state_summary(&state,None,&query(&[],0),&Default::default());
        prop_assert_eq!([s.active,s.waiting,s.needs_human,s.settled,s.snoozed], buckets);
        prop_assert_eq!(s.total,s.active+s.waiting+s.needs_human);
        prop_assert_eq!((s.total+s.settled+s.snoozed) as usize,cases.iter().filter(|c| c.0!=0).count());
        prop_assert_eq!(s.usage_pct,None);
    }
}

#[test]
fn summary_counts_only_placed_collisions_landings_and_failures() {
    let fixture = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    let conflict = fixture(include_str!(
        "../../../../fixtures/write-refused-event-v10.json"
    ));
    let mut stale = conflict.clone();
    stale["kind"] = json!("stale_base");
    let mut admitted = fixture(include_str!(
        "../../../../fixtures/write-waited-event-v10.json"
    ));
    admitted["holder_session_id"] = json!("peer");
    let mut refused = admitted.clone();
    refused["result"] = json!("refused_conflict");
    let mut failed = fixture(include_str!(
        "../../../../fixtures/check-recorded-event-v10.json"
    ));
    failed["check"]["result"] = json!({"type":"failed","exit_code":1});
    let landed = fixture(include_str!(
        "../../../../fixtures/turn-released-event-v10.json"
    ));
    let events: Vec<_> = [conflict, stale, admitted, refused, failed, landed]
        .into_iter()
        .enumerate()
        .map(|(i, e)| RecordedEvent {
            seq: i as u64 + 1,
            event: serde_json::from_value(e).unwrap(),
        })
        .collect();
    let counts = |n, from| {
        let s = state_summary(
            &State::default(),
            None,
            &query(&events[..n], from),
            &Default::default(),
        );
        (
            s.collisions_avoided_today,
            s.shipped_today,
            s.broken_builds_today,
        )
    };
    assert_eq!(counts(1, 5000), (1, 0, 0));
    assert_eq!(counts(2, 5000), (1, 0, 0));
    assert_eq!(counts(3, 5000), (2, 0, 0));
    assert_eq!(counts(4, 5000), (2, 0, 0));
    assert_eq!(counts(6, 5000), (2, 1, 1));
    assert_eq!(counts(6, 5001), (0, 0, 0));
}

#[test]
fn resumed_holder_starts_a_new_conflict_episode() {
    let refuse = |at| {
        json!({
            "type": "write_refused",
            "session_id": "alice",
            "workspace_id": "app",
            "kind": "conflict",
            "paths": ["src/api.rs"],
            "peer_session_id": "bob",
            "at_ms": at,
            "generation": 2
        })
    };
    let grant = |id| {
        json!({
            "type": "lease_granted",
            "lease": {
                "lease_id": id,
                "session_id": "bob",
                "workspace_id": "app",
                "paths": ["src/api.rs"],
                "generation": 2,
                "expires_at_ms": 9000,
                "status": "active"
            }
        })
    };
    let resume = json!({
        "type": "session_resumed",
        "exited": {"pid": 1, "start_token": "old"},
        "liveness": {
            "session_id": "bob",
            "process": {"pid": 2, "start_token": "new"},
            "status": "alive",
            "observed_at_ms": 6000,
            "generation": 2
        }
    });
    let events: Vec<_> = [
        grant("one"),
        refuse(5000),
        resume,
        grant("two"),
        refuse(7000),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, event)| RecordedEvent {
        seq: i as u64 + 1,
        event: serde_json::from_value(event).unwrap(),
    })
    .collect();
    let summary = state_summary(
        &State::default(),
        None,
        &query(&events, 0),
        &Default::default(),
    );
    assert_eq!(summary.collisions_avoided_today, 2);
}
