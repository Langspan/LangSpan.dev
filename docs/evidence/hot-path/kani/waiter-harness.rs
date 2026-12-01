#[kani::proof]
#[kani::unwind(1)]
fn a_waiter_cannot_reappear_without_renewal() {
    let now: u64 = kani::any();
    let later: u64 = kani::any();
    let generation: u64 = kani::any();
    let waiter = TurnWaiter {
        ticket: String::new(),
        workspace_id: String::new(),
        onto: String::new(),
        session_id: None,
        joined_ms: kani::any(),
        deadline_ms: kani::any(),
        seen_until_ms: kani::any(),
        generation: kani::any(),
    };
    let expires = waiter.deadline_ms.min(waiter.seen_until_ms);
    let eligible = still_waiting(&waiter, generation, now);
    assert_eq!(eligible, generation == waiter.generation && now < expires);
    if later >= now && !eligible {
        assert!(!still_waiting(&waiter, generation, later));
    }
    kani::cover!(
        eligible && later == expires && later > now,
        "eligible before the exact expiry boundary"
    );
    kani::cover!(
        generation != waiter.generation && now < expires,
        "generation alone excludes a ticket"
    );
    kani::cover!(
        expires == u64::MAX && now == u64::MAX,
        "largest time and deadline are reachable"
    );
}
