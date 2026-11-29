//! Standing decisions: what `decide` recorded and what `decisions` lists.

use langspan_core::RecordedDecision;

pub(super) fn print_decided(held: &RecordedDecision) {
    let decision = &held.decision;
    println!(
        "Recorded decision {}. Forget it with `langspan forget {} {}`.",
        decision.decision_id, decision.workspace_id, decision.decision_id
    );
}

pub(super) fn print_decisions(decisions: &[RecordedDecision]) {
    if decisions.is_empty() {
        println!("No standing decisions.");
    }
    for held in decisions {
        let decision = &held.decision;
        println!(
            "{} (session {}, at {} ms): {:?} in {}",
            decision.decision_id,
            decision.author.as_deref().unwrap_or("owner"),
            held.recorded_ms,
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
}
