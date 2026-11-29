//! The words of a peer's contract lines in a briefing (issue #716, ADR 0047).

use langspan_core::PeerWork;

use crate::text::quoted;

/// What the peer's line says of the contracts both intents name, one clause
/// for each: `plans to change contract "k"; your intent changes or reads it;`.
/// Contract keys are the project's own and have a fixed form, but are quoted
/// like any other text from a peer.
pub(super) fn clauses(peer: &PeerWork) -> String {
    let mut text = String::new();
    for (verb, mine, keys) in [
        (
            "plans to change",
            "your intent changes or reads it",
            &peer.contract_changes,
        ),
        (
            "plans to read",
            "your intent changes it",
            &peer.contract_reads,
        ),
    ] {
        for key in keys {
            text.push_str(&format!(" {verb} contract {}; {mine};", quoted(key)));
        }
    }
    text
}
