use langspan_core::{AgentState, Command, Outcome, State, decide, state_summary};
use proptest::prelude::*;
use serde_json::json;

proptest! {
    #[test]
    fn summary_partitions_local_dashboard_sessions(cases in prop::collection::vec((0u8..6,any::<bool>()), 1..12)) {
        let mut data = serde_json::to_value(State::default()).unwrap();
        data["generation"] = json!(2);
        let mut queue = Vec::new();
        for (i,&(kind,queued)) in cases.iter().enumerate() {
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
            if queued {
                queue.push(json!({"session_id":id,"workspace_id":"w","onto":"main","ticket":id,"generation":2,"joined_ms":0,"deadline_ms":9999,"seen_until_ms":9999}));
            }
        }
        data["turn_queues"]["target"]=json!(queue);
        let state:State=serde_json::from_value(data).unwrap();
        let Outcome::Dashboard{dashboard}=decide(&state,&Command::Dashboard,"read",5000).outcome else { panic!("missing dashboard") };
        let mut buckets=[0;4];
        for row in dashboard.agents {
            let id=row.session_id.unwrap();
            let i:usize=id.strip_prefix('s').unwrap().parse().unwrap();
            let (_,queued)=cases[i];
            buckets[match row.state {
                AgentState::EarlierRun=>continue,
                AgentState::Ended|AgentState::Exited=>2,
                _ if queued=>1,
                AgentState::Editing|AgentState::Active=>0,
                AgentState::Idle=>3
            }]+=1;
        }
        let s=state_summary(&state,None,0,&Default::default(),5000);
        prop_assert_eq!([s.active,s.waiting,s.settled,s.snoozed], buckets);
        prop_assert_eq!(s.total,s.active+s.waiting);
        prop_assert_eq!((s.total+s.settled+s.snoozed) as usize,cases.iter().filter(|c| c.0!=0).count());
    }
}
