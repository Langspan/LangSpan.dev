//! `plan`: splits planned work into independent groups (roadmap B18, issue #34)
//! using `langspan_core::plan_work`, index mentions, and live admissions/intents.

use super::Registration;
use super::unix::now_ms;
use langspan_core::{
    Command, ErrorCode, GraphCoverage, LiveClaim, Outcome, PlanLink, PlanUnit, State, plan_work,
};
use std::collections::BTreeSet;

const MENTIONS_PER_QUERY: u32 = crate::graph::MAX_RESULTS;

fn live_intent(state: &State, intent: &langspan_core::Intent, now: u64) -> bool {
    (intent.expires_at_ms.is_none() || intent.generation == state.generation())
        && intent.expires_at_ms.is_none_or(|deadline| now < deadline)
        && state
            .activity()
            .get(&intent.session_id)
            .is_none_or(|activity| !activity.ended)
        && state
            .session_liveness()
            .get(&intent.session_id)
            .is_none_or(|liveness| liveness.status != langspan_core::LivenessStatus::Exited)
}

fn live_claims(state: &State, workspace_id: &str, now: u64) -> Vec<LiveClaim> {
    let leases = state
        .leases()
        .values()
        .filter(|l| l.workspace_id == workspace_id && langspan_core::live_lease(state, l, now))
        .map(|l| (&l.session_id, &l.paths));
    let intents = state
        .intents()
        .values()
        .filter(|i| i.workspace_id == workspace_id && live_intent(state, i, now))
        .map(|i| (&i.session_id, &i.paths));
    leases
        .chain(intents)
        .flat_map(|(holder, paths)| {
            paths.iter().map(|path| LiveClaim {
                path: path.clone(),
                holder: holder.clone(),
            })
        })
        .collect()
}

fn read_links(
    graph: &crate::graph::Index,
    of: &Registration,
    units: &[PlanUnit],
) -> Result<((Vec<PlanLink>, bool), GraphCoverage), crate::Error> {
    let workspace_id = of.workspace_id.as_str();
    let cap = MENTIONS_PER_QUERY as usize;
    graph.with_coverage(of, |graph| {
        let mut links = Vec::new();
        let mut truncated = false;
        let mut seen = BTreeSet::new();
        for unit in units {
            for path in &unit.paths {
                if !seen.insert(path.as_str()) {
                    continue;
                }
                let (_, found) = graph.impact(workspace_id, path, MENTIONS_PER_QUERY)?;
                truncated |= found.len() > cap;
                links.extend(found.into_iter().take(cap).map(|f| PlanLink {
                    from: path.clone(),
                    to: f.path,
                    name: f.name,
                }));
            }
            for name in &unit.symbols {
                let found = graph.references(workspace_id, name, None, MENTIONS_PER_QUERY + 1)?;
                truncated |= found.len() > cap;
                for path in &unit.paths {
                    links.extend(found.iter().take(cap).map(|f| PlanLink {
                        from: path.clone(),
                        to: f.path.clone(),
                        name: name.clone(),
                    }));
                }
            }
        }
        Ok((links, truncated))
    })
}

/// Answers `plan`; without a complete scan, groups by shared files alone.
pub(super) fn plan_query(
    graph: Option<&crate::graph::Index>,
    state: &State,
    command: &Command,
) -> Result<Outcome, (ErrorCode, String)> {
    let Command::PlanWork {
        workspace_id,
        units,
    } = command
    else {
        return Err((ErrorCode::InvalidCommand, "not a plan query".into()));
    };
    let of = Registration::of(state, workspace_id).ok_or((
        ErrorCode::UnknownWorkspace,
        "workspace is not registered".into(),
    ))?;
    plan_work(units, &[], &[]).map_err(|e| (ErrorCode::InvalidRequest, e.message))?;
    let ((links, truncated), coverage) = match graph {
        Some(graph) => read_links(graph, &of, units)
            .map_err(|e| (ErrorCode::IndexUnavailable, e.to_string()))?,
        None => ((Vec::new(), false), GraphCoverage::default()),
    };
    let by_files_only = !coverage.scanned;
    let links = if by_files_only { Vec::new() } else { links };
    let live = live_claims(state, workspace_id, now_ms());
    let plan =
        plan_work(units, &links, &live).map_err(|e| (ErrorCode::InvalidRequest, e.message))?;
    Ok(Outcome::PlanWork {
        groups: plan.groups,
        edges: plan.edges,
        live: plan.live,
        coverage,
        by_files_only,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{LivenessStatus, PlanLive, ProcessIdentity, apply, decide};

    #[test]
    fn live_claims_use_the_renewed_intent_deadline() {
        let mut state = State::default();
        let mut record = |command, now| {
            let decision = decide(&state, &command, "fixture", now);
            assert!(!decision.events.is_empty(), "{:?}", decision.outcome);
            for event in decision.events {
                apply(&mut state, &event).unwrap();
            }
        };
        record(
            Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: "/work".into(),
            },
            0,
        );
        record(
            Command::SessionRegister {
                workspace_id: "w".into(),
                session_id: "a".into(),
                parent: None,
                headless: false,
            },
            0,
        );
        let intent = Command::IntentSet {
            session_id: "a".into(),
            paths: vec!["a.rs".into()],
            summary: "edit".into(),
            ttl_ms: Some(1000),
        };
        record(intent.clone(), 0);
        record(intent, 500);
        let claims = live_claims(&state, "w", 1001);
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].holder, "a");
        assert!(live_claims(&state, "w", 1501).is_empty());
    }

    #[test]
    fn plan_releases_an_intent_when_its_session_exits() {
        let mut state = State::default();
        let record = |state: &mut State, command| {
            let decision = decide(state, &command, "fixture", 1);
            assert!(!decision.events.is_empty(), "{:?}", decision.outcome);
            for event in decision.events {
                apply(state, &event).unwrap();
            }
        };
        let path = "src/api.rs";
        for command in [
            Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: "/work".into(),
            },
            Command::SessionRegister {
                workspace_id: "w".into(),
                session_id: "alice".into(),
                parent: None,
                headless: false,
            },
            Command::IntentSet {
                ttl_ms: None,
                session_id: "alice".into(),
                paths: vec![path.into()],
                summary: "Change API".into(),
            },
        ] {
            record(&mut state, command);
        }
        let plan = Command::PlanWork {
            workspace_id: "w".into(),
            units: vec![PlanUnit {
                id: "api".into(),
                paths: vec![path.into()],
                symbols: vec![],
            }],
        };
        let holders = |state: &State| match plan_query(None, state, &plan).unwrap() {
            Outcome::PlanWork { live, .. } => live,
            outcome => panic!("unexpected plan outcome: {outcome:?}"),
        };
        assert_eq!(
            holders(&state),
            [PlanLive {
                unit: "api".into(),
                path: path.into(),
                holder: "alice".into(),
            }]
        );
        record(
            &mut state,
            Command::ObserveSessionLiveness {
                session_id: "alice".into(),
                process: ProcessIdentity {
                    pid: 7,
                    start_token: "boot-1".into(),
                },
                status: LivenessStatus::Exited,
            },
        );
        assert_eq!(holders(&state), []);
    }

    #[test]
    fn plan_releases_an_intent_set_after_its_session_ended() {
        let mut state = State::default();
        let path = "src/api.rs";
        let intent: Command = serde_json::from_value(serde_json::json!({
            "op": "intent_set",
            "session_id": "alice",
            "paths": [path],
            "summary": "Change API",
        }))
        .unwrap();
        for command in [
            Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: "/work".into(),
            },
            Command::SessionRegister {
                workspace_id: "w".into(),
                session_id: "alice".into(),
                parent: None,
                headless: false,
            },
            Command::SessionEnd {
                session_id: "alice".into(),
                trail: None,
            },
            intent,
        ] {
            let decision = decide(&state, &command, "fixture", 1);
            assert!(!decision.events.is_empty(), "{:?}", decision.outcome);
            for event in decision.events {
                apply(&mut state, &event).unwrap();
            }
        }
        assert!(state.activity()["alice"].ended);
        assert!(state.session_liveness().get("alice").is_none());
        assert!(state.intents().contains_key("alice"));
        let plan = Command::PlanWork {
            workspace_id: "w".into(),
            units: vec![PlanUnit {
                id: "api".into(),
                paths: vec![path.into()],
                symbols: vec![],
            }],
        };
        match plan_query(None, &state, &plan).unwrap() {
            Outcome::PlanWork { live, .. } => assert_eq!(live, []),
            outcome => panic!("unexpected plan outcome: {outcome:?}"),
        }
    }
}
