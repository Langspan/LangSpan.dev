use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::sessions::finished;
use crate::shared::related_workspace;
use crate::{
    BRIEF_HORIZON_MS, CONTEXT_NAMES, Concern, CoreError, KnownVersions, State, SymbolRef, error,
    work_paths,
};

pub const RANK_CANDIDATES: u32 = 256;
pub(crate) const QUALIFIER_BYTES: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "reason", rename_all = "snake_case", deny_unknown_fields)]
pub enum RankReason {
    OwnFile { edited: bool },
    PeerEditing { session_id: String },
    Exported,
    QualifiedInPrompt,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Dependent {
    pub path: String,
    pub mentions: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rank_reasons: Vec<RankReason>,
}

#[derive(Debug, Clone, Default)]
pub struct RankInputs<'a> {
    pub edited: BTreeSet<String>,
    pub read: Option<&'a KnownVersions>,
    pub peers: BTreeMap<String, String>,
    pub qualifiers: Vec<String>,
}

impl<'a> RankInputs<'a> {
    pub fn among(&self, definitions: impl Iterator<Item = String>) -> Concern<'a> {
        let own = self.edited.iter().chain(self.peers.keys()).cloned();
        Concern {
            own: own.chain(definitions).collect(),
            read: self.read,
        }
    }

    pub fn own(&self, path: &str) -> Option<bool> {
        let edited = self.edited.contains(path);
        (edited || self.read.is_some_and(|read| read.get(path).is_some())).then_some(edited)
    }

    fn qualified(&self, path: &str) -> bool {
        self.qualifiers.iter().any(|qualifier| {
            if qualifier.contains('/') {
                format!("/{path}/").contains(&format!("/{qualifier}/"))
            } else {
                let file = path.rsplit('/').next().unwrap_or(path);
                let stem = file.split('.').next().unwrap_or(file);
                stem == qualifier || path.split('/').any(|part| part == qualifier)
            }
        })
    }

    fn reasons(&self, path: &str, exported: bool) -> Vec<RankReason> {
        let mut reasons = Vec::new();
        if let Some(edited) = self.own(path) {
            reasons.push(RankReason::OwnFile { edited });
        }
        if let Some(session_id) = self.peers.get(path) {
            reasons.push(RankReason::PeerEditing {
                session_id: session_id.clone(),
            });
        }
        if exported {
            reasons.push(RankReason::Exported);
        }
        if self.qualified(path) {
            reasons.push(RankReason::QualifiedInPrompt);
        }
        reasons
    }
}

fn class(reasons: &[RankReason]) -> [bool; 4] {
    let absent = |wanted: fn(&RankReason) -> bool| !reasons.iter().any(wanted);
    [
        absent(|r| matches!(r, RankReason::OwnFile { .. })),
        absent(|r| matches!(r, RankReason::PeerEditing { .. })),
        absent(|r| matches!(r, RankReason::Exported)),
        absent(|r| matches!(r, RankReason::QualifiedInPrompt)),
    ]
}

pub fn validate_rank(qualifiers: &[String]) -> Result<(), CoreError> {
    let invalid = || {
        error(
            "invalid_graph_context",
            "Rank with at most 12 distinct qualifiers, each a relative path or name of 1 to 128 ASCII letters, digits, underscores, hyphens, dots or slashes",
        )
    };
    let distinct: BTreeSet<&String> = qualifiers.iter().collect();
    if qualifiers.len() > CONTEXT_NAMES
        || distinct.len() != qualifiers.len()
        || !qualifiers.iter().all(|q| is_qualifier(q))
    {
        return Err(invalid());
    }
    Ok(())
}

pub fn is_qualifier(qualifier: &str) -> bool {
    (1..=QUALIFIER_BYTES).contains(&qualifier.len())
        && qualifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-./".contains(&byte))
        && !qualifier
            .split('/')
            .any(|part| part.is_empty() || part == "..")
}

pub fn rank_inputs<'a>(
    state: &'a State,
    workspace_id: &str,
    session_id: &str,
    qualifiers: &[String],
    now_ms: u64,
) -> RankInputs<'a> {
    let mut inputs = RankInputs {
        qualifiers: qualifiers.to_vec(),
        ..RankInputs::default()
    };
    let me = state.sessions.get(session_id);
    if let Some(me) = me.filter(|me| me.workspace_id == workspace_id) {
        let (editing, _, _) = work_paths(state, &me.session_id, now_ms);
        let activity = state.activity.get(&me.session_id);
        inputs.read = activity.map(|activity| &activity.known);
        let touched = activity.into_iter().flat_map(|activity| &activity.touched);
        inputs.edited.extend(editing);
        (inputs.edited).extend(touched.map(|touch| touch.path.clone()));
    }
    let mut latest: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for peer in state.sessions.values() {
        if peer.session_id == session_id
            || peer.generation != state.generation
            || !related_workspace(state, workspace_id, &peer.workspace_id)
            || me.and_then(|me| me.parent.as_deref()) == Some(peer.session_id.as_str())
            || finished(state, &peer.session_id)
        {
            continue;
        }
        let (editing, recent, _) = work_paths(state, &peer.session_id, now_ms);
        let worked = editing.into_iter().map(|path| (path, now_ms)).chain(
            recent
                .into_iter()
                .filter(|r| r.age_ms <= BRIEF_HORIZON_MS)
                .map(|r| (r.path, now_ms.saturating_sub(r.age_ms))),
        );
        for (path, at_ms) in worked {
            let entry = latest
                .entry(path)
                .or_insert((at_ms, peer.session_id.clone()));
            if at_ms > entry.0 {
                *entry = (at_ms, peer.session_id.clone());
            }
        }
    }
    inputs.peers = latest
        .into_iter()
        .map(|(path, (_, id))| (path, id))
        .collect();
    inputs
}

pub fn rank_definitions(inputs: &RankInputs, definitions: &mut [SymbolRef]) {
    for symbol in definitions.iter_mut() {
        symbol.rank_reasons = Some(inputs.reasons(&symbol.path, symbol.exported));
    }
    definitions.sort_by(|a, b| {
        let key = |s: &SymbolRef| class(s.rank_reasons.as_deref().unwrap_or(&[]));
        key(a)
            .cmp(&key(b))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
}

pub fn rank_dependents(inputs: &RankInputs, files: &[(String, u32)]) -> Vec<Dependent> {
    let mut ranked: Vec<Dependent> = files
        .iter()
        .map(|(path, mentions)| Dependent {
            path: path.clone(),
            mentions: *mentions,
            rank_reasons: inputs.reasons(path, false),
        })
        .collect();
    ranked.sort_by(|a, b| {
        class(&a.rank_reasons)
            .cmp(&class(&b.rank_reasons))
            .then_with(|| b.mentions.cmp(&a.mentions))
            .then_with(|| a.path.cmp(&b.path))
    });
    ranked
}
