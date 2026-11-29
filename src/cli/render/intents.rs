//! An intent and the work it overlaps (issue #715).

use langspan_core::{Intent, IntentOverlaps, OverlapKind};

pub(super) fn print_intent(intent: &Intent, overlaps: &IntentOverlaps) -> Result<(), crate::Error> {
    println!(
        "Intent for {}: {} on {:?}.",
        intent.session_id,
        serde_json::to_string(&intent.summary)?,
        intent.paths
    );
    for entry in &overlaps.entries {
        let kind = match entry.kind {
            OverlapKind::Intent => "intent",
            OverlapKind::Admission => "admission",
            OverlapKind::PromptTarget => "prompt target",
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
