# When a waiting push ticket expires

At b65d3f87017169ce0c6fc74cb543a91f991779b5 the coordinator uses `still_waiting` to select the queue shown to callers and to remove expired tickets before placement. An unchanged ticket is eligible exactly while its generation matches and the earlier of its two deadlines is in the future. Once ineligible, it stays ineligible as time advances, provided the ticket and current generation stay fixed.

The harness extracts the actual `TurnWaiter` fields and predicate from the given revision. Kani 0.68.0 and CBMC 6.11.0 checked symbolic 64-bit generations, times and deadlines, inclusive of zero and the maximum value. String fields are empty and the optional session is absent. The predicate never inspects them. The loop unwinding bound is one. There are no loops in the predicate. Run from the repository root, with Kani available and an empty private directory on the data volume.

```sh
sh docs/evidence/hot-path/kani/check-waiter.sh b65d3f87017169ce0c6fc74cb543a91f991779b5 "$OUT"
```

Zero of 109 checks failed. All three reachability checks succeeded, covering a ticket eligible before exact expiry, exclusion on generation alone, and the largest representable time and deadline. Two checks inside standard-library formatting and allocation were unreachable. Kani warned about caller-location and foreign-function constructs. Its reachability checks for those constructs passed.

Changing the deadline comparison from strict to inclusive makes the first assertion fail. A concrete witness is current and ticket generation zero, now and deadline both one, seen-until two. The original excludes this ticket. The mutation admits it.

```sh
sed 's/waiter.deadline_ms > now_ms/waiter.deadline_ms >= now_ms/' "$OUT/waiter.rs" > "$OUT/mutated.rs"
(cd "$OUT" && kani --harness a_waiter_cannot_reappear_without_renewal mutated.rs)
```

This is a safety property of one immutable ticket under a nondecreasing clock. It requires no scheduler fairness. A retry can create or renew a ticket. Queue progress also depends on the holder relinquishing the turn and the waiter retrying. The model does not execute a Git push, the daemon, storage or concurrent callers.
