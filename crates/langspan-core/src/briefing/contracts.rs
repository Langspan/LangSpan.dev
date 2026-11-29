//! Named contracts in a briefing (issue #716, ADR 0047): a peer's line says
//! which contracts its intent changes or reads that the asking session's
//! intent changes or reads. Each contract is told once per peer. Advisory.

use crate::{Intent, PeerWork, Session, State};

/// The contracts `theirs` meets `mine` on, as the peer's line names them:
/// those it changes, then those it only reads. Empty without both intents.
pub(super) fn meetings(
    state: &State,
    me: &Session,
    theirs: Option<&Intent>,
) -> (Vec<String>, Vec<String>) {
    let mine = state
        .intents
        .get(&me.session_id)
        .filter(|intent| intent.generation == state.generation);
    let (Some(mine), Some(theirs)) = (mine, theirs) else {
        return (Vec::new(), Vec::new());
    };
    let (mut changes, reads) =
        crate::intent_overlaps::contract_meetings(&mine.changes, &mine.reads, theirs);
    changes.sort();
    (changes, reads)
}

pub(super) fn is_empty(peer: &PeerWork) -> bool {
    peer.contract_changes.is_empty() && peer.contract_reads.is_empty()
}

fn key(peer: &PeerWork, kind: &str, contract: &str) -> u64 {
    super::item_key(&["peer", &peer.session_id, kind, contract])
}

/// The peer's contract lines, for the signature; empty when it has none, so
/// a briefing without them keeps the signature it had before.
pub(super) fn signature(peer: &PeerWork) -> String {
    let mut text = String::new();
    for (label, keys) in [
        ("contract_changes", &peer.contract_changes),
        ("contract_reads", &peer.contract_reads),
    ] {
        if !keys.is_empty() {
            text.push_str(&format!("|{label}:{}", keys.join(",")));
        }
    }
    text
}

/// The item keys of the peer's contracts, for what a session was told.
pub(super) fn keys(peer: &PeerWork) -> Vec<u64> {
    let changes = peer
        .contract_changes
        .iter()
        .map(|c| key(peer, "contract_changes", c));
    let reads = peer
        .contract_reads
        .iter()
        .map(|c| key(peer, "contract_reads", c));
    changes.chain(reads).collect()
}

/// Leaves the peer only the contracts `keep` calls news; whether any is.
pub(super) fn keep_news(peer: &mut PeerWork, mut keep: impl FnMut(u64) -> bool) -> bool {
    let (changes, reads) = (peer.contract_changes.clone(), peer.contract_reads.clone());
    let mut news = |kind: &str, all: Vec<String>| -> Vec<String> {
        all.into_iter()
            .filter(|contract| keep(key(peer, kind, contract)))
            .collect()
    };
    let (changes, reads) = (
        news("contract_changes", changes),
        news("contract_reads", reads),
    );
    peer.contract_changes = changes;
    peer.contract_reads = reads;
    !is_empty(peer)
}
