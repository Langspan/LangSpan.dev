//! Predicted conflicts of typed intents in a briefing (issue #33, ADR 0017):
//! a peer's plan to rename, change, remove or move a symbol is told when the
//! asking session's plan or recent files meet that name, and the asking
//! session's own plan is told when the peer's files do. Informs only. The
//! files that mention a name come from the index (`TypedMentions`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{Intent, IntentPart, PartKind, PeerWork, Session, State, concerned_paths};

/// Files per predicted conflict a briefing names.
const PREDICTED_PATHS: usize = 3;

/// The files that mention each typed symbol, as the index finds them: a
/// name match, not a resolved call. `complete` is false without a finished
/// scan, and a prediction that needs the files then says it is unavailable.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TypedMentions {
    pub files: BTreeMap<String, BTreeSet<String>>,
    #[serde(default)]
    pub complete: bool,
}

/// One predicted conflict between a typed part and another session's work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PredictedConflict {
    pub kind: PartKind,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// True when the part is the asking session's own and the peer's files
    /// mention the symbol; false when it is the peer's.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub yours: bool,
    /// The files that mention the symbol: the asking session's when the part
    /// is the peer's, the peer's when it is the asking session's. Empty when
    /// the two plans name the same symbol.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

fn live<'a>(state: &State, intent: Option<&'a Intent>) -> &'a [IntentPart] {
    intent
        .filter(|intent| intent.generation == state.generation)
        .map_or(&[], |intent| intent.parts.as_slice())
}

/// The predicted conflicts of `me` and `peer`, and whether one could not be
/// checked against files because the index is incomplete.
pub(super) fn predict(
    state: &State,
    me: &Session,
    (mine, theirs): (Option<&Intent>, Option<&Intent>),
    peer: &Session,
    mentions: &TypedMentions,
    now_ms: u64,
) -> (Vec<PredictedConflict>, bool) {
    let (mine, theirs) = (live(state, mine), live(state, theirs));
    let (my_files, their_files) = (
        concerned_paths(state, me, now_ms),
        concerned_paths(state, peer, now_ms),
    );
    let files = |symbol: &str, among: &BTreeSet<String>| -> Vec<String> {
        mentions.files.get(symbol).map_or_else(Vec::new, |files| {
            files
                .intersection(among)
                .take(PREDICTED_PATHS)
                .cloned()
                .collect()
        })
    };
    let mut found = Vec::new();
    for part in theirs {
        let paths = files(&part.symbol, &my_files);
        if !paths.is_empty() || mine.iter().any(|own| own.symbol == part.symbol) {
            found.push(conflict(part, false, paths));
        }
    }
    for part in mine {
        if theirs.iter().any(|other| other.symbol == part.symbol) {
            continue;
        }
        let paths = files(&part.symbol, &their_files);
        if !paths.is_empty() {
            found.push(conflict(part, true, paths));
        }
    }
    let unavailable = !mentions.complete && !(mine.is_empty() && theirs.is_empty());
    (found, unavailable)
}

fn conflict(part: &IntentPart, yours: bool, paths: Vec<String>) -> PredictedConflict {
    PredictedConflict {
        kind: part.kind,
        symbol: part.symbol.clone(),
        to: part.to.clone(),
        yours,
        paths,
    }
}

pub(super) fn is_empty(peer: &PeerWork) -> bool {
    peer.predicted.is_empty() && !peer.prediction_unavailable
}

fn key(peer: &PeerWork, conflict: &PredictedConflict) -> u64 {
    let side = if conflict.yours { "yours" } else { "theirs" };
    super::item_key(&[
        "peer",
        &peer.session_id,
        "predicted",
        side,
        conflict.kind.word(),
        &conflict.symbol,
        conflict.to.as_deref().unwrap_or(""),
    ])
}

fn unavailable_key(peer: &PeerWork) -> u64 {
    super::item_key(&["peer", &peer.session_id, "prediction_unavailable"])
}

/// The peer's predictions, for the signature; empty when it has none, so a
/// briefing without them keeps the signature it had before.
pub(super) fn signature(peer: &PeerWork) -> String {
    let mut text = String::new();
    for conflict in &peer.predicted {
        text.push_str(&format!("|predicted:{:016x}", key(peer, conflict)));
    }
    if peer.prediction_unavailable {
        text.push_str("|prediction_unavailable");
    }
    text
}

/// The item keys of the peer's predictions, for what a session was told.
pub(super) fn keys(peer: &PeerWork) -> Vec<u64> {
    let mut keys: Vec<u64> = peer.predicted.iter().map(|c| key(peer, c)).collect();
    if peer.prediction_unavailable {
        keys.push(unavailable_key(peer));
    }
    keys
}

/// Leaves the peer only the predictions `keep` calls news; whether any is.
pub(super) fn keep_news(peer: &mut PeerWork, mut keep: impl FnMut(u64) -> bool) -> bool {
    let all = peer.predicted.clone();
    peer.predicted = all.into_iter().filter(|c| keep(key(peer, c))).collect();
    peer.prediction_unavailable = peer.prediction_unavailable && keep(unavailable_key(peer));
    !is_empty(peer)
}
