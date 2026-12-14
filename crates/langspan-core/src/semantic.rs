#[cfg(test)]
mod sim_tests;
#[cfg(test)]
mod tests;

use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SemanticEdge {
    pub relation: String,
    pub symbol: String,
    pub hops: u8,
}

pub(crate) fn refusal_retry_after_ms(expires_at_ms: u64, now_ms: u64) -> u64 {
    expires_at_ms
        .saturating_sub(now_ms)
        .clamp(1, u64::from(MAX_WAIT_MS))
}

pub(super) struct SymbolEdit<'a> {
    lease_id: &'a str,
    path: &'a str,
    symbol: &'a str,
    public: bool,
    claimed: bool,
    interface_changed: bool,
}

pub(crate) struct DirectUse<'a> {
    workspace: &'a str,
    path: &'a str,
    imported_module: Option<&'a str>,
    reference: &'a str,
}

struct LeaseSymbols {
    session: String,
    workspace: String,
    paths: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Default)]
pub(crate) struct SemanticClaims {
    by_lease: BTreeMap<String, LeaseSymbols>,
}

pub(super) fn replay_events(
    state: &mut State,
    events: &[Event],
    mut tracking: Option<(&mut SemanticClaims, &[SymbolEdit<'_>])>,
) -> Result<(), CoreError> {
    for event in events {
        apply(state, event)?;
        if let Some((claims, edits)) = &mut tracking {
            claims.observe(event, edits);
        }
    }
    Ok(())
}

impl SemanticClaims {
    pub(crate) fn observe_edit(&mut self, edit: &SymbolEdit<'_>) {
        if edit.public
            && (edit.claimed || edit.interface_changed)
            && !edit.symbol.is_empty()
            && let Some(symbols) = self
                .by_lease
                .get_mut(edit.lease_id)
                .and_then(|lease| lease.paths.get_mut(edit.path))
        {
            symbols.insert(edit.symbol.into());
        }
    }

    fn observe(&mut self, event: &Event, edits: &[SymbolEdit<'_>]) {
        match event {
            Event::LeaseGranted { lease } => {
                self.by_lease
                    .entry(lease.lease_id.clone())
                    .or_insert_with(|| LeaseSymbols {
                        session: lease.session_id.clone(),
                        workspace: lease.workspace_id.clone(),
                        paths: lease
                            .paths
                            .iter()
                            .cloned()
                            .map(|p| (p, BTreeSet::new()))
                            .collect(),
                    });
                for edit in edits.iter().filter(|edit| edit.lease_id == lease.lease_id) {
                    self.observe_edit(edit);
                }
            }
            Event::LeaseCompleted { lease_id } | Event::LeaseExpired { lease_id } => {
                self.by_lease.remove(lease_id);
            }
            Event::MessageSent { message, .. }
                if matches!(message.to, Recipient::NextSession { .. }) =>
            {
                self.by_lease.retain(|_, held| {
                    if message.from.as_ref() == Some(&held.session)
                        && message.workspace_id == held.workspace
                    {
                        held.paths.retain(|path, _| !message.paths.contains(path));
                    }
                    !held.paths.is_empty()
                });
            }
            Event::Booted { .. } => self.by_lease.clear(),
            Event::SessionEnded { session_id } => {
                self.by_lease.retain(|_, held| &held.session != session_id)
            }
            Event::SessionResumed { liveness, .. } => {
                self.by_lease
                    .retain(|_, held| held.session != liveness.session_id);
            }
            _ => {}
        }
    }
}

fn session_open(state: &State, session: &SessionId) -> bool {
    state
        .sessions
        .get(session)
        .is_some_and(|found| found.generation == state.generation)
        && state
            .activity
            .get(session.as_str())
            .is_none_or(|activity| !activity.ended)
}

struct Block {
    lease_id: String,
    session_id: String,
    module: String,
    symbol: String,
    path: String,
    expires_at_ms: u64,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SemanticAdmission<'a> {
    claims: Option<&'a SemanticClaims>,
    uses: &'a [DirectUse<'a>],
}

pub(crate) fn decide_with_semantics(
    state: &State,
    command: &Command,
    request_id: &str,
    now_ms: u64,
    semantic: SemanticAdmission<'_>,
) -> Decision {
    match decide_checked(state, command, request_id, now_ms, semantic) {
        Ok(mut decision) => {
            let settled = policy::settle(state, &decision.events, now_ms);
            decision.events.extend(settled);
            decision
        }
        Err(error) => Decision {
            events: Vec::new(),
            outcome: Outcome::Error {
                code: error.code,
                message: error.message,
            },
        },
    }
}

impl SemanticAdmission<'_> {
    fn blocks(self, state: &State, me: &Session, paths: &[String], now_ms: u64) -> Vec<Block> {
        let Some(claims) = self.claims else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (id, symbols) in &claims.by_lease {
            let Some(lease) = state.leases.get(id) else {
                continue;
            };
            if lease.session_id == me.session_id
                || lease.workspace_id != me.workspace_id
                || symbols.session != lease.session_id
                || symbols.workspace != lease.workspace_id
                || !live_lease(state, lease, now_ms)
                || !session_open(state, &SessionId::from(lease.session_id.as_str()))
            {
                continue;
            }
            for usage in self.uses {
                if usage.workspace == me.workspace_id
                    && let Some(module) = usage.imported_module
                    && symbols
                        .paths
                        .get(module)
                        .is_some_and(|names| names.contains(usage.reference))
                    && paths.iter().any(|p| p == usage.path)
                {
                    found.push(Block {
                        lease_id: id.clone(),
                        session_id: lease.session_id.clone(),
                        module: module.into(),
                        symbol: usage.reference.into(),
                        path: usage.path.into(),
                        expires_at_ms: lease.expires_at_ms,
                    });
                    break;
                }
            }
        }
        found
    }

    pub(crate) fn conflicts(
        self,
        state: &State,
        me: &Session,
        paths: &[String],
        now_ms: u64,
    ) -> Vec<Conflict> {
        self.blocks(state, me, paths, now_ms)
            .into_iter()
            .map(|hit| Conflict {
                lease_id: hit.lease_id,
                session_id: hit.session_id,
                paths: vec![hit.module],
                regions: Vec::new(),
            })
            .collect()
    }

    pub(crate) fn hold(
        self,
        state: &State,
        me: &Session,
        paths: &[String],
        now_ms: u64,
    ) -> Option<Decision> {
        let hit = self.blocks(state, me, paths, now_ms).into_iter().next()?;
        let retry_after_ms = refusal_retry_after_ms(hit.expires_at_ms, now_ms);
        let summary = format!(
            "{} holds exported symbol {} in {}, which {} uses; retry after {} ms or wait for release.",
            hit.session_id, hit.symbol, hit.module, hit.path, retry_after_ms
        );
        Some(Decision {
            events: Vec::new(),
            outcome: Outcome::SemanticConflict {
                holder_session_id: hit.session_id,
                symbol: hit.symbol.clone(),
                edge: SemanticEdge {
                    relation: "uses".into(),
                    symbol: hit.symbol,
                    hops: 1,
                },
                requested_scope: hit.path,
                holder_scope: hit.module,
                retry_after_ms,
                summary,
            },
        })
    }
}
