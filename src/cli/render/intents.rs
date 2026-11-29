//! An intent and the work it overlaps (issue #715).

use langspan_core::{Intent, IntentOverlap, IntentOverlaps, OverlapKind};

pub(super) fn print_intent(intent: &Intent, overlaps: &IntentOverlaps) -> Result<(), crate::Error> {
    println!(
        "Intent for {}: {} on {:?}.",
        intent.session_id,
        serde_json::to_string(&intent.summary)?,
        intent.paths
    );
    if !intent.changes.is_empty() || !intent.reads.is_empty() {
        println!(
            "Contracts: changes {:?}; reads {:?}.",
            intent.changes, intent.reads
        );
    }
    for entry in &overlaps.entries {
        if entry.kind == OverlapKind::Contract {
            println!("{}", contract_line(entry));
            continue;
        }
        let kind = match entry.kind {
            OverlapKind::Intent => "intent",
            OverlapKind::Admission => "admission",
            OverlapKind::PromptTarget => "prompt target",
            OverlapKind::Contract => "contract",
        };
        let worktree = entry
            .worktree
            .as_ref()
            .map(|root| format!(" in {root}"))
            .unwrap_or_default();
        println!(
            "Overlap: session {} {kind}{worktree} on {:?}.",
            entry.session_id, entry.paths
        );
    }
    if overlaps.omitted > 0 {
        println!("{} more overlapping entries not listed.", overlaps.omitted);
    }
    if overlaps.worktrees_unavailable {
        println!(
            "Overlaps in other worktrees are unavailable until LangSpan has scanned this checkout; only this checkout's are listed."
        );
    }
    Ok(())
}

/// "Overlap: session alice plans to change contract "event-types"; ..."
fn contract_line(entry: &IntentOverlap) -> String {
    let quoted = |keys: &[String]| {
        keys.iter()
            .map(|key| format!("{key:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !entry.changes.is_empty() {
        parts.push(format!(
            "plans to change contract {}; your intent changes or reads it",
            quoted(&entry.changes)
        ));
    }
    if !entry.reads.is_empty() {
        parts.push(format!(
            "reads contract {}; your intent changes it",
            quoted(&entry.reads)
        ));
    }
    format!(
        "Overlap: session {} {}.",
        entry.session_id,
        parts.join("; and ")
    )
}
