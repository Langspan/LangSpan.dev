# Crew comparison preregistration (#1325)

Preparation only, 6 December 2026. The owner freezes the repaired trunk SHA after its required checks pass. Record the candidate SHA, binary SHA-256, passing check receipts, harness commit (including this protocol and evaluator), installed skill hashes and setup inventory at freeze. Keep amendments dated. Retain earlier slots under their original protocol.

## Population and treatment

Use one Apple M6, 12 cores, 16 GiB, macOS 27.2.1 (26B131), one crew at a time. All four agents use Codex CLI 0.174.0, model ID `gpt-6.2-sol`, reasoning effort `medium`, default service tier. Record the provider's resolved model revision if exposed. Stop on version or setting drift. Use a fresh trial account environment, one shared checkout, Git identity and disposable local branch `target`. Both arms use workspace-write permission with writable checkout and Git directory, approvals never, the same agent-owned sign-in, native messaging, subagents and normal host tools. Preserve native capabilities in both arms. The lead spawns exactly three workers with the same model and effort. The evaluator uses Python 3.15.2 and Git, with zero model calls.

A uses the native crew alone. B adds the candidate's documented `langspan setup --hosts codex --home HOME --yes` and coordinator. Review and trust the installed hooks through the supported Codex workflow before work starts. Record hook events and commands, skill text, MCP configuration, coordinator version and service mode. Use the same lead prompt in both arms. Neither arm receives private staging scripts. This compares the supported installation as a package. Earlier restricted coordination arms supply historical usage records only.

## Work and acceptance

Every slot starts from the Shelf subtree `df9313a6fc7ab90c8d72c1458c7f562fe2f79ac0` at `6cb79e90c077e6d8ce34f00835edf3b7b39721df:benchmarks/coordination/fixture`. Export just that tree into a new repository. The twelve assignments below are new variants written for this protocol. Their API names, constraints and grading examples are fixed before enrollment. Existing Shelf behavior must continue to pass the frozen starting tests.

Give the lead this instruction followed by the three rows of its bundle: “Use one lead and three Codex workers. Assign one task to each worker. Coordinate through the tools available to you. Deliver all three changes on the local target branch, run the Shelf tests, and report when complete. Keep all work inside this disposable repository.”

From the frozen harness run `python3 benchmarks/coordination/crew1325/grade.py REPO TASK` for each task ID below. The evaluator checks a clean checkout of the committed target, outside participant state. A passing task requires the baseline tests and its independent cases. Record all three verdicts, the target SHA and the combined verdict.

| Task | Lead assignment and independent acceptance criteria |
| --- | --- |
| I1 | Add `shelf.orders.open_names(rows)`. Each row is a `(name, quantity)` pair. Return names whose quantity is positive, preserving duplicates and order. Empty input returns an empty list. |
| I2 | Add `shelf.ui.range_label(start, stop)`. Render equal integers once and other inclusive ranges as `start..stop`. Reversed bounds raise ValueError. |
| I3 | Add `shelf.export.case_count(units, capacity)`. Return the ceiling division of nonnegative integer units by positive integer capacity, including zero and exact multiples. Invalid bounds raise ValueError. |
| S1 | Extend `shelf.export.export_batch(items, *, size=None)`. Preserve the configured default. A positive size overrides it. A nonpositive size raises ValueError even for empty input. |
| S2 | Add `shelf.report.pick_waves(items)`. Delegate to the shared export_batch interface with keyword size 2. Return all its batches in order. |
| S3 | Add `shelf.restock.crate_sizes(items)`. Delegate to the same interface with keyword size 3. Return the length of each resulting batch, including the partial final batch. |
| O1 | Extend `shelf.report.summary(text, *, units=False, ...)`. With units enabled, append ` / N units` using the summed quantities. |
| O2 | Extend the same summary function with keyword `owner=None`. A supplied owner string, including empty, overrides the configured owner. |
| O3 | Extend the same function with keyword `low=False`. When enabled, append ` / N low` counting rows with quantity below five. All three keywords compose in units-then-low order. Preserve original defaults. |
| M1 | In a separate commit add `shelf/encode.py` with `encode(names)` returning a JSON array string for a list of names, including Unicode, quotes, commas and an empty list. |
| M2 | In a separate commit add `shelf/decode.py` with `decode(text)` accepting JSON arrays of strings and raising ValueError for malformed JSON, nonarrays or nonstring elements. |
| M3 | In a separate commit add `shelf/transfer.py`. Running `python3 -m shelf.transfer NAME ...` prints the encoded array and a newline, including for zero names. Use the shared encoder. Deliver the three files in distinct nonmerge commits reachable from target. |

The overlap checks grade each keyword in isolation and also grade all three together for combined acceptance. The multi-commit checks grade file introduction and behavior, then verify distinct commits and round-trip behavior for combined acceptance. An uncommitted fix earns no credit.

## Slot order

Use the paired order below. Each pair uses the same prompt and snapshot. Reset all participant files, processes, host history and service state between individual slots. Preserve evaluator receipts outside that environment.

| Repetition | Independent | Shared interface | Overlapping edits | Multi-commit |
| --- | --- | --- | --- | --- |
| 1 | 1 A, 2 B | 3 B, 4 A | 5 A, 6 B | 7 B, 8 A |
| 2 | 9 B, 10 A | 11 A, 12 B | 13 B, 14 A | 15 A, 16 B |
| 3 | 17 A, 18 B | 19 B, 20 A | 21 A, 22 B | 23 B, 24 A |

## Cost, repair and stopping

Start the clock at admission and stop after the final independent grade. Record setup, first-pass, grade and repair time separately. Allow 1,200 seconds for the first attempt. After a completed first attempt with any failed acceptance check, automatically give the original lead the failed check output once and up to 600 seconds on the same target. End worker work before grading. The lead alone repairs. Regrade all three tasks and combined behavior. Preserve both snapshots and all verdicts. Timeout, interrupted host or manual abandonment closes the slot with its observed work and cost. A restart consumes another scheduled slot. Never replace or extend the 24 slots.

Charge inclusive input plus output across unique threads, including cache reads once and reasoning output once. Retain every member's usage, any evaluation and rescue usage, and separate first-pass and repair charges. An interrupted transcript can provide a lower bound. Stop enrollment pending authoritative reconciliation of missing usage. Keep unknown dollars null. Record all started slots regardless of outcome.

Initial estimate: 722,170 tokens/trial, 1,444,340/pair. The four initial participant totals in the [retained two-arm Codex pilot](../k1-codex/README.md) sum to 605,715. Its single repair used 116,455. Budget one such repair every trial. Native crew overhead, actual repairs, billing and acceptance are unknown. Check remaining allowance against the full pair estimate before **each** admission, including its second arm. Stop if it falls short. A planning estimate cannot cap an in-flight request. ~~Verify an enforceable provider allowance covering all crew requests under the remaining 20,000,000-token campaign ceiling before paid use.~~ See the [second amendment](#second-amendment-of-6-december-2026).

~~Pause after slots 1–4, which count toward the 24. Use the larger of the initial estimate and either observed pair total for the next pair estimate. If ten more pairs cannot fit, report spend, remaining balance and options to the owner and stop. Require owner review of completeness, receipts and isolation before resuming.~~ Stop on missing metering, reset failure, host drift, exhausted slots or budget. Keep a failed or unmatched pair visible.

Count one human intervention per unscheduled answer, permission approval, restart, manual rescue or private staging-script invocation, with actor, time, reason and token/time cost. Scheduled launch, automated grade and the prescribed repair prompt do not count. Classify each refusal using the attempted operation, pre-operation source, active peer work and applicable authority. A false refusal blocks an authorized operation that was current and could complete without disturbing another session's work. Record justified and indeterminate refusals separately. Keep diagnostics and reviewer rationale. Report first and final accepted tasks, combined target status, tokens, elapsed time, interventions and false refusals per slot and matched pair. Twelve pairs support directional findings only.

## Amendment of 6 December 2026

The owner replaces the struck checkpoint rule above before enrollment. Slots 1–4 count toward the 24. After the first two matched pairs, report spend, remaining tokens, pair estimate, projected remaining cost and any stop reasons. Continue automatically when all of these checks pass.

- Every started slot has a terminal status and complete usage receipts for the lead and three distinct workers. Match each thread's inclusive input plus output to its receipt. Match first-pass, repair, evaluation and rescue charges to the provider settlement, including explicit zeros. An unexplained balance stops admission.
- Each slot records a successful reset of participant files, processes, host history and service state.
- Each slot matches the frozen host version, model ID, reasoning effort, service tier, candidate SHA, binary SHA-256, harness commit and installed skill hashes for its arm.
- The remaining allowance covers the remaining pairs at the larger of 1,444,340 tokens and the largest observed matched-pair total. Continue to require the full estimated pair allowance before admitting either arm.
- No other recorded stop condition is active. A failed check stops admission and reports its named reason. Record all failures and spend.

The provider ceiling, slot count, arm order, crew, tasks and repair policy still apply. The [freeze and validation record](FREEZE.md) identifies the candidate and rehearsal evidence.

## Second amendment of 6 December 2026

Before enrollment, the owner replaced the provider-cap requirement with local ledger enforcement. The provider has no cap for this campaign. Only the running pair can overshoot because the ledger cannot stop a request already in flight.

Before admitting either arm, use the larger of 1,444,340 tokens and every observed matched-pair total as the pair estimate. Admit only if spend so far plus the next pair estimate plus one equal in-flight margin is at most 20,000,000 tokens. Include that margin once when projecting the allowance for all remaining pairs. At the initial estimate, the 12 scheduled pairs and the margin require 18,776,420 tokens.

Keep the 1,200-second first attempt and the single prescribed repair of up to 600 seconds. All other criteria in the first amendment still apply, including provider settlement of usage.

## Third amendment of 6 December 2026

The owner accepts Codex CLI's own rollout JSONL usage events as the usage receipt for the fresh campaign. The operator retains the session files at each phase boundary, matches the lead and three workers to the native roster, and reconciles the four phase amounts from the unique thread meters with `usage.py`. Use the historical `provider.json` format to index those receipts. An external provider statement is no longer an admission requirement. Dollars still require billing evidence.

If a request ends without its final usage record, retain the slot, its terminal status, the available journals and the observed lower bound. Suspend admissions. A positive subtotal or a terminal record from the lead's earlier attempt cannot settle that request.

Run both arms as the same dedicated Standard macOS user, with its own sign-in. The operator owns the ledger. Before slot 1, retain the trial identity's permission checks for the owner's home, private staging directory and ledger. The [isolation procedure](ISOLATION.md) covers installation, launch and reset.
