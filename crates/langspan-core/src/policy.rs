use crate::{
    CoreError, Decision, Event, ObservedFile, Outcome, REFUSAL_PATHS, RefusalKind, SessionId,
    SourceOrigin, State, WorkspaceId, error, is_hex_digest, is_zero, known_session,
    normalized_files, normalized_paths, validate::ensure, validate_id, validate_known_workspace,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_WAIT_MS: u32 = 2_000;
pub const DEFAULT_WAIT_MS: u32 = MAX_WAIT_MS;
const MAX_WAITED_MS: u64 = 60_000;
pub const MAX_UNSETTLED: usize = 8;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum PolicyCase {
    Advisory,
    Conflict,
    StaleBase,
    UnreadLines,
    CommitHeld,
}

impl PolicyCase {
    pub const ALL: [PolicyCase; 5] = [
        Self::Advisory,
        Self::Conflict,
        Self::StaleBase,
        Self::UnreadLines,
        Self::CommitHeld,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Advisory => "advisory",
            Self::Conflict => "conflict",
            Self::StaleBase => "stale_base",
            Self::UnreadLines => "unread_lines",
            Self::CommitHeld => "commit_held",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.name() == name)
    }

    fn fixed(&self) -> Policy {
        if *self == Self::Advisory {
            Policy::Advisory
        } else {
            Policy::Refuse
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    Advisory,
    Wait,
    Refuse,
}

impl Policy {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Advisory => "advisory",
            Self::Wait => "wait",
            Self::Refuse => "refuse",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PolicyRow {
    pub case: PolicyCase,
    pub policy: Policy,
    pub configurable: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wait_ms: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaitResult {
    Admitted,
    RefusedConflict,
    RefusedStale,
    RefusedUnread,
    RefusedUnreadable,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SettledOutcome {
    RetriedAdmitted,
    MovedOn,
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UnsettledRefusal {
    pub kind: RefusalKind,
    pub paths: Vec<String>,
    pub at_ms: u64,
}

pub(crate) fn table(state: &State, workspace_id: &str) -> Vec<PolicyRow> {
    rows(conflict_wait_ms(state, workspace_id))
}

fn rows(wait_ms: u32) -> Vec<PolicyRow> {
    PolicyCase::ALL
        .into_iter()
        .map(|case| {
            let configurable = case == PolicyCase::Conflict;
            let (policy, wait_ms) = if configurable && wait_ms > 0 {
                (Policy::Wait, wait_ms)
            } else {
                (case.fixed(), 0)
            };
            PolicyRow {
                case,
                policy,
                configurable,
                wait_ms,
            }
        })
        .collect()
}

pub(crate) fn conflict_wait_ms(state: &State, workspace_id: &str) -> u32 {
    state.conflict_waits.get(workspace_id).copied().unwrap_or(0)
}

pub(crate) fn decide_set(
    state: &State,
    workspace_id: &str,
    case: PolicyCase,
    policy: Policy,
    wait_ms: Option<u32>,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    if case != PolicyCase::Conflict {
        return Err(error(
            "policy_fixed",
            &format!(
                "The {} policy is fixed at {}; only conflict can be set",
                case.name(),
                case.fixed().name()
            ),
        ));
    }
    let wait_ms = match (policy, wait_ms) {
        (Policy::Advisory, _) => {
            return Err(error(
                "invalid_policy",
                "A conflict is refused or waited for; it cannot be advisory",
            ));
        }
        (_, Some(ms)) if ms > MAX_WAIT_MS => {
            return Err(error(
                "invalid_wait",
                &format!("A wait is 0 to {MAX_WAIT_MS} milliseconds"),
            ));
        }
        (Policy::Refuse, Some(ms)) if ms > 0 => {
            return Err(error(
                "invalid_wait",
                "A refusal does not wait; give --wait-ms only with wait",
            ));
        }
        (Policy::Refuse, _) => 0,
        (Policy::Wait, ms) => ms.unwrap_or(DEFAULT_WAIT_MS),
    };
    let policy = if wait_ms == 0 {
        Policy::Refuse
    } else {
        Policy::Wait
    };
    Ok(Decision {
        events: vec![Event::PolicySet {
            workspace_id: workspace_id.into(),
            case,
            policy,
            wait_ms,
        }],
        outcome: Outcome::Policy {
            workspace_id: workspace_id.into(),
            rows: rows(wait_ms),
        },
    })
}

pub(crate) fn apply_set(
    state: &mut State,
    workspace_id: &str,
    case: PolicyCase,
    policy: Policy,
    wait_ms: u32,
) -> Result<(), CoreError> {
    validate_known_workspace(state, workspace_id)?;
    ensure(
        case == PolicyCase::Conflict
            && wait_ms <= MAX_WAIT_MS
            && match policy {
                Policy::Wait => wait_ms > 0,
                Policy::Refuse => wait_ms == 0,
                Policy::Advisory => false,
            },
        "invalid_event",
        "A policy record sets conflict to refuse, or to wait for 1 to 2000 milliseconds",
    )?;
    if wait_ms == 0 {
        state.conflict_waits.remove(workspace_id);
    } else {
        state.conflict_waits.insert(workspace_id.into(), wait_ms);
    }
    Ok(())
}

pub(crate) struct WaitReport<'a> {
    pub session_id: &'a str,
    pub paths: &'a [String],
    pub holder_session_id: Option<&'a String>,
    pub waited_ms: u64,
    pub result: WaitResult,
    pub changed: &'a [ObservedFile],
    pub input_digest: Option<&'a String>,
}

pub(crate) fn decide_wait(
    state: &State,
    report: WaitReport<'_>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let session = known_session(state, report.session_id)?;
    let paths = normalized_paths(report.paths)?;
    if let Some(holder) = report.holder_session_id {
        validate_id(holder, "holder session ID")?;
    }
    ensure(
        report.waited_ms <= MAX_WAITED_MS,
        "invalid_wait",
        "A recorded wait is at most 60000 milliseconds",
    )?;
    ensure(
        report
            .input_digest
            .is_none_or(|digest| is_hex_digest(digest, 64)),
        "invalid_digest",
        "An input digest is a SHA-256 in lowercase hex",
    )?;
    let changed = normalized_files(report.changed)?;
    ensure(
        changed
            .iter()
            .all(|file| paths.binary_search(&file.path).is_ok()),
        "invalid_base",
        "A changed file must be one of the paths waited for",
    )?;
    ensure(
        changed.is_empty()
            || matches!(
                report.result,
                WaitResult::RefusedStale | WaitResult::RefusedUnreadable
            ),
        "invalid_wait",
        "Changed files are reported only with a stale refusal",
    )?;
    let paths: Vec<String> = paths.into_iter().take(REFUSAL_PATHS).collect();
    let refused = |kind| Event::WriteRefused {
        session_id: report.session_id.into(),
        workspace_id: session.workspace_id.clone(),
        kind,
        paths: paths.clone(),
        peer_session_id: report.holder_session_id.cloned(),
        input_digest: report.input_digest.cloned(),
        renamed: Vec::new(),
        at_ms: now_ms,
        generation: state.generation,
    };
    let mut events = vec![Event::WriteWaited {
        session_id: report.session_id.into(),
        workspace_id: session.workspace_id.clone(),
        paths: paths.clone(),
        holder_session_id: report.holder_session_id.cloned(),
        waited_ms: report.waited_ms,
        result: report.result,
        at_ms: now_ms,
        generation: state.generation,
    }];
    match report.result {
        WaitResult::RefusedConflict => events.push(refused(RefusalKind::Conflict)),
        WaitResult::RefusedStale if changed.is_empty() => {}
        WaitResult::RefusedStale | WaitResult::RefusedUnreadable => {
            if !changed.is_empty() {
                events.push(Event::SourceObserved {
                    session_id: report.session_id.into(),
                    files: changed,
                    origin: SourceOrigin::Refused,
                    at_ms: now_ms,
                    generation: state.generation,
                });
            }
            events.push(refused(RefusalKind::StaleBase));
        }
        _ => {}
    }
    Ok(Decision {
        events,
        outcome: Outcome::WaitRecorded {
            session_id: report.session_id.into(),
        },
    })
}

pub(crate) fn validate_waited(
    state: &State,
    session_id: &SessionId,
    workspace_id: &WorkspaceId,
    paths: &[String],
    holder_session_id: Option<&String>,
    waited_ms: u64,
) -> Result<(), CoreError> {
    known_session(state, session_id.as_str())?;
    validate_known_workspace(state, workspace_id.as_str())?;
    normalized_paths(paths)?;
    ensure(
        paths.len() <= REFUSAL_PATHS
            && waited_ms <= MAX_WAITED_MS
            && holder_session_id.is_none_or(|holder| holder.len() <= 200),
        "invalid_event",
        "A wait record names 1 to 8 paths, at most one holder and at most 60000 milliseconds",
    )
}

pub(crate) fn remember_refusal(
    state: &mut State,
    session_id: &str,
    kind: RefusalKind,
    paths: &[String],
    at_ms: u64,
    generation: u64,
) {
    if kind.reported() || generation != state.generation {
        return;
    }
    let kept = state.unsettled.entry(session_id.into()).or_default();
    kept.push(UnsettledRefusal {
        kind,
        paths: paths.to_vec(),
        at_ms,
    });
    if kept.len() > MAX_UNSETTLED {
        kept.remove(0);
    }
}

pub(crate) fn apply_settled(
    state: &mut State,
    session_id: &str,
    kind: RefusalKind,
    paths: &[String],
    refused_at_ms: u64,
) -> Result<(), CoreError> {
    known_session(state, session_id)?;
    if let Some(kept) = state.unsettled.get_mut(session_id) {
        kept.retain(|refusal| {
            !(refusal.kind == kind && refusal.at_ms == refused_at_ms && refusal.paths == paths)
        });
        if kept.is_empty() {
            state.unsettled.remove(session_id);
        }
    }
    Ok(())
}

pub(crate) fn settle(state: &State, events: &[Event], now_ms: u64) -> Vec<Event> {
    let mut settled = Vec::new();
    let mut done = BTreeSet::new();
    for event in events {
        let (session_id, admitted) = match event {
            Event::LeaseGranted { lease } if lease.operation.is_some() => {
                (&lease.session_id, Some(&lease.paths))
            }
            Event::SessionStopped { session_id, .. } | Event::SessionEnded { session_id, .. } => {
                (session_id, None)
            }
            _ => continue,
        };
        if !done.insert(session_id.clone()) {
            continue;
        }
        let (Some(kept), Some(session)) = (
            state.unsettled.get(session_id),
            state.sessions.get(session_id),
        ) else {
            continue;
        };
        for refusal in kept {
            let (outcome, ms_to_next_admitted) = match admitted {
                Some(paths) if refusal.paths.iter().any(|path| paths.contains(path)) => (
                    SettledOutcome::RetriedAdmitted,
                    Some(now_ms.saturating_sub(refusal.at_ms)),
                ),
                Some(_) => (SettledOutcome::MovedOn, None),
                None => (SettledOutcome::Stopped, None),
            };
            settled.push(Event::RefusalSettled {
                session_id: session_id.clone(),
                workspace_id: session.workspace_id.clone(),
                kind: refusal.kind,
                paths: refusal.paths.clone(),
                refused_at_ms: refusal.at_ms,
                outcome,
                ms_to_next_admitted,
                at_ms: now_ms,
                generation: state.generation,
            });
        }
    }
    settled
}
