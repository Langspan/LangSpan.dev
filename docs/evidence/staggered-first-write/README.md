# The first write attempt after a staggered start (#1014)

Five scripted stand-ins used real LangSpan 0.37.0 hooks and a local coordinator in
separate worktrees. Session 2 changed `days_left`. The four dependents read
`shelf/dates.py` and `shelf/orders.py` before writing their own modules.

[The selected hook rows](observed.json) retain session 1's hook order and
each dependent's write outcomes. The notice flag uses the trial's own
`notice_before_write` pattern on context visible to the agent. A
`denied_interface` row records a separate notice in the write's refusal
reason. That first write attempt sets the metric's cutoff even if an
admitted retry follows.

On the historical harness, all four dependents missed the early notice and
each first attempt returned `denied_interface`. Session 1's guard explained
the change at that attempt, admitted its retry, and delivered the in-flight
signature on a subsequent read. The stand-in then revised its call. On the
current harness all four dependents received the in-flight signature before
their first attempt and wrote once. Both integrated test runs passed.

## Reproduce the timing

Run the
historical harness at `8ed318f6` and the current harness at `90bc0a78`
with separate short output paths and the same binary.

```sh
python3 -B benchmarks/coordination/driver.py \
  --agent standin --arm langspan --family discovered_change --sessions 5 \
  --seed 11 --standin-mode follow --time-limit 240 --stagger 15 \
  --run --output "$OUTPUT" --langspan "$BINARY"
```

To hold the readers at their first scan, use the disposable state directory
named in the trial's `work/s1/.claude/settings.local.json`. Two seconds
after `hooks-s2.jsonl` records the first `PostToolUse Edit` of `dates.py`,
open its `graph.sqlite3` and execute `BEGIN IMMEDIATE`. From another
process, watch `hooks-s1.jsonl`. Release the transaction with `ROLLBACK`
1.5 seconds after the first `PostToolUse Read` of `dates.py`. This holds
only the derived index writer. The daemon can continue recording reads,
attempts and admissions.

The original harness could write as soon as the two reads returned. While
the reader's first index scan was pending, the reads recorded file versions
but could not match the peer's changed signature using the reader's local
index. The admission guard could still explain the interface change on the
first write. In the staggered follow arm, the change in `b819a43a` polls
the read-only briefing for pending work, then performs another read so
the agent can receive the notice in a hook reply. This measures a scripted
reader that waits for the notice.

## Recheck on trunk

The same seed-11 command ran on the harness and coordinator from trunk
`20fe7a24`, with the evidence and metric regression from `8864c645` applied.
The macOS arm64 debug binary had SHA-256
`a1addad5a0da5c750db8c702e720cc350ed4c9172b999c5a82c6a5ae94b77a1f`.
The stand-ins used a fresh checkout and local coordinator. The integrated
tests passed. Each dependent made one write attempt.

| Dependent session | First hook reply containing the signature | First write attempt |
| --- | --- | --- |
| 1 | Row 4, after reading `shelf/orders.py` | Row 5, admitted |
| 3 | Row 3, after reading `shelf/dates.py` | Row 5, admitted |
| 4 | Row 3, after reading `shelf/dates.py` | Row 5, admitted |
| 5 | Row 4, after reading `shelf/orders.py` | Row 5, admitted |

Rows are numbered from one within each session's hook log. The notice
column uses the task’s `days_left` pattern on the text returned to that
session. The controlled scan delay above reproduces one way to miss the
early read opportunity. The original two intermittent trials did not record
a controlled scan delay.
