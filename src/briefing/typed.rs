//! Predicted-conflict clauses in a peer's briefing line (issue #33, ADR 0017).

use crate::text::quoted;
use langspan_core::PeerWork;

/// One clause per predicted conflict, plus an unavailability note if needed.
pub(super) fn clauses(peer: &PeerWork) -> String {
    let files = |paths: &[String]| {
        paths
            .iter()
            .map(|p| quoted(p))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut text = String::new();
    for conflict in &peer.predicted {
        let (word, symbol) = (conflict.kind.word(), quoted(&conflict.symbol));
        let target = conflict
            .to
            .as_deref()
            .map_or_else(String::new, |to| format!(" to {}", quoted(to)));
        text.push_str(&match (conflict.yours, conflict.paths.is_empty()) {
            (false, true) => format!(" plans to {word} {symbol}{target}; your plan names it too;"),
            (false, false) => format!(
                " plans to {word} {symbol}{target}; your recent file {} mentions it;",
                files(&conflict.paths)
            ),
            (true, _) => format!(
                " its recent file {} mentions {symbol}, which you plan to {word}{target};",
                files(&conflict.paths)
            ),
        });
    }
    if peer.prediction_unavailable {
        text.push_str(
            " typed plans were not checked against files: the index has no finished scan;",
        );
    }
    text
}
