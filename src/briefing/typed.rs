//! The words of a peer's predicted-conflict lines in a briefing (issue #33,
//! ADR 0017): a plan to rename, change, remove or move a symbol that the
//! other session's plan or files meet. Symbols and paths come from peers and
//! the index, so they are quoted like any other text from a peer.

use langspan_core::{PeerWork, PredictedConflict};

use crate::text::quoted;

/// The target of a rename or move, as ` to "name"`; empty without one.
fn target(conflict: &PredictedConflict) -> String {
    conflict
        .to
        .as_deref()
        .map_or_else(String::new, |to| format!(" to {}", quoted(to)))
}

fn files(paths: &[String]) -> String {
    paths
        .iter()
        .map(|path| quoted(path))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One clause for each predicted conflict, then a note when some could not
/// be checked: `plans to rename "a" to "b"; your recent file "f" mentions it;`.
pub(super) fn clauses(peer: &PeerWork) -> String {
    let mut text = String::new();
    for conflict in &peer.predicted {
        let (word, symbol, target) = (
            conflict.kind.word(),
            quoted(&conflict.symbol),
            target(conflict),
        );
        text.push_str(&match (conflict.yours, conflict.paths.is_empty()) {
            (false, true) => {
                format!(" plans to {word} {symbol}{target}; your plan names it too;")
            }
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
