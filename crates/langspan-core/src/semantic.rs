#[cfg(test)]
mod tests;

use crate::*;
use std::collections::{BTreeMap, BTreeSet};

#[cfg_attr(not(test), expect(dead_code, reason = "E04 supplies symbol edits"))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum SymbolEffect {
    Claim,
    InterfaceChange,
    Body,
}

#[cfg_attr(not(test), expect(dead_code, reason = "E04 supplies symbol edits"))]
struct SymbolEdit<'a> {
    path: &'a str,
    symbol: &'a str,
    public: bool,
    effect: SymbolEffect,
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

#[cfg_attr(not(test), expect(dead_code, reason = "E04 feeds claims"))]
impl SemanticClaims {
    fn observe_edit(&mut self, lease_id: &str, edit: &SymbolEdit<'_>) {
        if edit.public
            && edit.effect != SymbolEffect::Body
            && !edit.symbol.is_empty()
            && let Some(symbols) = self
                .by_lease
                .get_mut(lease_id)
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
                for edit in edits {
                    self.observe_edit(&lease.lease_id, edit);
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
                        held.paths.retain(|path, _| {
                            !message.paths.is_empty() && !message.paths.contains(path)
                        });
                    }
                    !held.paths.is_empty()
                });
            }
            Event::Booted { .. } => self.by_lease.clear(),
            Event::SessionEnded { session_id } => {
                self.by_lease.retain(|_, held| &held.session != session_id)
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) enum SemanticAdmission<'a> {
    #[default]
    Disabled,
    #[cfg_attr(not(test), expect(dead_code, reason = "E07 enables semantic blocking"))]
    Enabled {
        claims: &'a SemanticClaims,
        uses: &'a [DirectUse<'a>],
    },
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
    pub(crate) fn hold(
        self,
        state: &State,
        me: &Session,
        paths: &[String],
        now_ms: u64,
    ) -> Option<Decision> {
        let Self::Enabled { claims, uses } = self else {
            return None;
        };
        for (id, symbols) in &claims.by_lease {
            let Some(lease) = state.leases.get(id) else {
                continue;
            };
            if lease.session_id == me.session_id
                || lease.workspace_id != me.workspace_id
                || symbols.session != lease.session_id
                || symbols.workspace != lease.workspace_id
                || !live_lease(state, lease, now_ms)
                || !live_session(state, &lease.session_id)
            {
                continue;
            }
            for usage in uses {
                if usage.workspace == me.workspace_id
                    && let Some(module) = usage.imported_module
                    && symbols
                        .paths
                        .get(module)
                        .is_some_and(|names| names.contains(usage.reference))
                    && paths.iter().any(|p| p == usage.path)
                {
                    return Some(Decision {
                        events: Vec::new(),
                        outcome: Outcome::Conflict {
                            holders: vec![Conflict {
                                lease_id: id.clone(),
                                session_id: lease.session_id.clone(),
                                paths: vec![module.into()],
                                regions: Vec::new(),
                            }],
                        },
                    });
                }
            }
        }
        None
    }
}
