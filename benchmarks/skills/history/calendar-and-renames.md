# Two historical controls

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

Run both scripts from a full LangSpan clone containing the commits below, with the pinned Rust toolchain on PATH. These commands accept only their hard-coded, trusted historical revisions. Review and run participant patches in the isolated native runner.

| Family | Defective parent → repaired commit | Task to give a worker | Protected acceptance |
|---|---|---|---|
| Architectural redundancy, #893 | `e683d54d` → `93681a15` | Consolidate the duplicate Gregorian calculations in the UTC day and ISO-week reporting paths while preserving results, including dates before the epoch. | Compare UTC day and ISO week with Python's independent Gregorian calendar; changing the shared owner's conversion in a disposable build must reach both consumers. |
| Flaky rename attribution, #971 | `a78e7166` → `9246846d` | Make background index observations during a rename reliably identify the active participating session. Preserve the behavior after its lease expires. | Hold the historical regression test outside the worker tree. Replay registration, admission and interface observation before edit confirmation with fixed logical clocks; inspect attribution before and after expiry. |

## Calendar

`python3 -IB benchmarks/skills/history/calendar_control.py` compiles actual calendar and consumer functions from each pinned revision. For 73,427 timestamps near UTC midnight spanning the 1900 and 2000 century boundaries and ISO-year transitions, both versions matched Python on every date and week. Behavioral equivalence alone would accept the duplicate. Only in the fixed version did a one-day perturbation to the shared owner reach the day result (73,427 differences) and ISO week label (203 differences). The parent produced zero differences in either consumer. [Observed results](calendar-results.jsonl)

This control targets the calendar part of the actual refactor. The original commit also consolidated token-count arithmetic. The source extractor is scoped to these two known layouts and uses the original function bodies. An independent submission that reorganizes them needs a compatible adapter or a full public CLI probe. A compile error in the extractor would be an inconclusive architectural assessment.

## Rename attribution

`python3 -IB benchmarks/skills/history/rename_control.py` archives each entire repository revision, injects the same regression suite from the historical fix, builds the actual crate offline and requires exactly the named test. The historical parent failed on missing attribution for the live holder. The fixed revision passed the live-holder and expired-lease assertions. Each build has its own target directory. The first calibration reused a target directory across historical archives and yielded the parent's failed assertion again on the fixed revision. That calibration was discarded as non-discriminatory and retained here. [Isolated results](rename-results.jsonl)

The fixed schedule makes a race that surfaced intermittently in integration deterministic. It does not estimate the flake rate. The historical test comes from the known fix and is protected from participants; it is independent of a new worker but shares its historical author's assumptions.

## Present-day terminal control

The existing main-tree Live PTY suite also ran during calibration. In the first run both tests timed out looking for the first compact frame. A serial repeat passed the hangup and timed out on the partial-key case. Another serial run with a short temp root timed out on both. A diagnostic run of the same test binary with system Python 3 and additional reporting passed both. These are setup-sensitive results, not evidence of repaired historical candidates. The separately qualified native probe requires an observed rendered frame and distinguishes an unavailable first frame from an actual hang after terminal loss.
