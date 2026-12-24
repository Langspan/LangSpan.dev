#[cfg(test)]
mod sim_tests;
#[cfg(test)]
mod tests;

use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SemanticEdge {
    pub relation: String,
    pub symbol: String,
    pub hops: u8,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SemanticStatus {
    Cold,
    Warm,
}

pub(crate) fn refusal_retry_after_ms(expires_at_ms: u64, now_ms: u64) -> u64 {
    expires_at_ms
        .saturating_sub(now_ms)
        .clamp(1, u64::from(MAX_WAIT_MS))
}

pub(super) struct SymbolEdit<'a> {
    pub lease_id: &'a str,
    pub path: &'a str,
    pub symbol: &'a str,
    pub public: bool,
    pub claimed: bool,
    pub interface_changed: bool,
}

pub(super) struct DirectUse<'a> {
    pub workspace: &'a str,
    pub path: &'a str,
    pub imported_module: Option<&'a str>,
    pub reference: &'a str,
}

struct LeaseSymbols {
    session: String,
    workspace: String,
    paths: BTreeMap<String, BTreeMap<String, Option<String>>>,
}

#[derive(Default)]
pub struct SemanticClaims {
    by_lease: BTreeMap<String, LeaseSymbols>,
}

#[cfg(test)]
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

impl<'a> Extend<&'a Event> for SemanticClaims {
    fn extend<T: IntoIterator<Item = &'a Event>>(&mut self, events: T) {
        for event in events {
            self.observe(event, &[]);
        }
    }
}

impl SemanticClaims {
    pub fn record_grant(
        &mut self,
        cmd: &Command,
        outcome: &Outcome,
        is_public: impl Fn(&str, &str, &str) -> bool,
    ) {
        let Outcome::Admitted { lease } = outcome else {
            return;
        };
        self.record_grant_for(cmd, lease, is_public);
    }

    pub(crate) fn record_grant_for(
        &mut self,
        cmd: &Command,
        lease: &Lease,
        is_public: impl Fn(&str, &str, &str) -> bool,
    ) {
        let Command::AdmitTool { keys, base, .. } = cmd else {
            return;
        };
        for key in keys {
            let UnitKey::Symbol { path, symbol } = &key.key else {
                continue;
            };
            let [name] = symbol.as_slice() else { continue };
            let Some(FileState::Present { digest, .. }) =
                base.iter().find(|f| &f.path == path).map(|f| &f.state)
            else {
                continue;
            };
            self.record_edit(
                &SymbolEdit {
                    lease_id: &lease.lease_id,
                    path,
                    symbol: name,
                    public: is_public(path, name, digest),
                    claimed: key.kind == ChangeKind::Replace,
                    interface_changed: matches!(
                        key.kind,
                        ChangeKind::SignatureChange | ChangeKind::Rename | ChangeKind::Remove
                    ),
                },
                Some(digest),
            );
        }
    }

    pub fn decide(
        &self,
        state: &State,
        command: &Command,
        request_id: &str,
        now_ms: u64,
        lookup: DependencyLookup<'_>,
    ) -> Decision {
        decide_with_semantics(
            state,
            command,
            request_id,
            now_ms,
            SemanticAdmission {
                claims: Some(self),
                lookup: Some(lookup),
                uses: &[],
            },
        )
    }

    pub(crate) fn holds(
        &self,
        state: &State,
        session: &str,
        module: &str,
        symbol: &str,
        now_ms: u64,
        seen: impl Fn(&str) -> bool,
    ) -> bool {
        self.holds_where(session, module, symbol, |id| {
            seen(id)
                && state.leases.get(id).is_some_and(|lease| {
                    lease.session_id == session && live_lease(state, lease, now_ms)
                })
        })
    }

    pub(crate) fn holds_where(
        &self,
        session: &str,
        module: &str,
        symbol: &str,
        seen: impl Fn(&str) -> bool,
    ) -> bool {
        self.by_lease.iter().any(|(id, claim)| {
            claim.session == session
                && claim
                    .paths
                    .get(module)
                    .is_some_and(|names| names.contains_key(symbol))
                && seen(id)
        })
    }

    fn observe_edit(&mut self, edit: &SymbolEdit<'_>) {
        self.record_edit(edit, None);
    }

    fn record_edit(&mut self, edit: &SymbolEdit<'_>, base_digest: Option<&str>) {
        if (edit.public || base_digest.is_some())
            && (edit.claimed || edit.interface_changed)
            && !edit.symbol.is_empty()
            && let Some(symbols) = self
                .by_lease
                .get_mut(edit.lease_id)
                .and_then(|lease| lease.paths.get_mut(edit.path))
        {
            symbols.insert(
                edit.symbol.into(),
                if edit.public {
                    None
                } else {
                    base_digest.map(str::to_owned)
                },
            );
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
                            .map(|p| (p, BTreeMap::new()))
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
            Event::WorkspaceRemoved { workspace_id }
            | Event::WorkspaceMoved {
                workspace: Workspace { workspace_id, .. },
                ..
            } => {
                self.by_lease
                    .retain(|_, lease| lease.workspace != *workspace_id);
            }
            Event::Booted { .. } => self.by_lease.clear(),
            Event::SessionEnded { session_id, .. } => {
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

type DependencyLookup<'a> = &'a dyn Fn(&str, &str, &str, Option<&str>) -> bool;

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
    pub lookup: Option<DependencyLookup<'a>>,
    pub claims: Option<&'a SemanticClaims>,
    pub uses: &'a [DirectUse<'a>],
}

pub(super) fn decide_with_semantics(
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
            'modules: for (module, names) in &symbols.paths {
                for (reference, base) in names {
                    let requester = paths.iter().find(|path| {
                        if let Some(lookup) = self.lookup {
                            lookup(module, reference, path, base.as_deref())
                        } else {
                            base.is_none()
                                && self.uses.iter().any(|usage| {
                                    usage.workspace == me.workspace_id
                                        && usage.path == path.as_str()
                                        && usage.imported_module == Some(module)
                                        && usage.reference == reference
                                })
                        }
                    });
                    let Some(path) = requester else { continue };
                    found.push(Block {
                        lease_id: id.clone(),
                        session_id: lease.session_id.clone(),
                        module: module.clone(),
                        symbol: reference.clone(),
                        path: path.clone(),
                        expires_at_ms: lease.expires_at_ms,
                    });
                    break 'modules;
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
                exclusive_files: false,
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
        let retry_after_ms = if state.permission_holds.contains_key(&hit.lease_id) {
            u64::from(DEFAULT_WAIT_MS)
        } else {
            refusal_retry_after_ms(hit.expires_at_ms, now_ms)
        };
        let summary = format!(
            "{} holds exported symbol {} in {}, which {} uses; retry after {} ms or wait for release.",
            hit.session_id, hit.symbol, hit.module, hit.path, retry_after_ms
        );
        Some(Decision {
            events: Vec::new(),
            outcome: Outcome::SemanticConflict {
                semantic_status: None,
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
