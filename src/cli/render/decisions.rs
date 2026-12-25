//! Standing decisions: what `decide` recorded and what `decisions` lists.

use langspan_core::RecordedDecision;

pub(super) fn print_decided(held: &RecordedDecision) {
    let decision = &held.decision;
    println!(
        "Recorded decision {}. Forget it with `langspan forget {} {}`.",
        decision.decision_id, decision.workspace_id, decision.decision_id
    );
}

pub(super) fn print_decisions(decisions: &[RecordedDecision], next: &Option<String>) {
    if decisions.is_empty() {
        println!("No standing decisions.");
    }
    // `recorded_ms` counts from boot: shown as an age, never as a time.
    let now = crate::time::clock::now_ms();
    for held in decisions {
        let decision = &held.decision;
        println!(
            "{} ({}, {}): {:?} in {}",
            decision.decision_id,
            (decision.author.as_ref()).map_or_else(
                || "recorded without a session".into(),
                |author| format!("session {author}")
            ),
            now.checked_sub(held.recorded_ms)
                .map_or_else(|| "age unknown".into(), super::ago),
            decision.text,
            decision.paths.join(", ")
        );
        for line in &decision.keep {
            println!("  keep:  {line:?}");
        }
        for line in &decision.avoid {
            println!("  avoid: {line:?}");
        }
    }
    if let (Some(next), Some(last)) = (next, decisions.last()) {
        let workspace = &last.decision.workspace_id;
        println!("More: langspan decisions {workspace} --after {next}");
    }
}
