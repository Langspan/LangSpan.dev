/// `briefing` without the items `briefing_keys` keys: what a text that
/// shows none of them placed.
pub(super) fn none_placed(briefing: &langspan_core::Briefing) -> langspan_core::Briefing {
    let mut placed = briefing.clone();
    placed.messages.clear();
    placed.inflight.clear();
    placed.stale_reads.clear();
    placed.checkout_changes.clear();
    placed.notes.clear();
    placed.interface_changes.clear();
    placed.peers.clear();
    placed
}

/// Keep the items of `items` whose entry in `placed` is true.
pub(super) fn keep_placed<T>(items: &mut Vec<T>, placed: &[bool]) {
    let mut index = 0;
    items.retain(|_| {
        index += 1;
        placed.get(index - 1).copied().unwrap_or(false)
    });
}
