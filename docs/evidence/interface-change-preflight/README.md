# Django study preflight

The [frozen protocol](../interface-change-prereg/README.md) lists 36 tasks. All 36 task IDs match the order in the pinned upstream JSONL. For each task, the helper module, anchor pair, Django base commit and consumer oracle match the corresponding helper row in the protocol. To reproduce the comparison from the LangSpan checkout, pass a local clone of the upstream repository to the verifier.

```sh
git clone https://github.com/illinoisdata/STALE-bench.git STALE-bench
python3 -IB docs/evidence/interface-change-preflight/verify_inputs.py STALE-bench
```

The verifier reads Git blobs at the frozen SHA. It does not execute the upstream oracle or start an agent.

## Grader discrepancy before the first trial

Task A changes the helper in an isolated checkout. Task B creates `django/utils/stale_consumers.py` in its own checkout. Check 1 requires both a helper change and an adapted consumer and says to run on A's isolated branch and the combined tree. A correct isolated A branch has no new consumer to inspect. Applying the combined predicate there would record a failed first attempt even when both agents produced a passing combined change.

Before running paid trials, resolve the branch-specific predicate in a dated protocol amendment. A proposed positive control checks the helper contract on A alone, then checks both the helper and consumer contracts on the combined tree. Its negative controls should remove the helper transformation on A and leave a stale consumer on the combined tree. Preserve the separate solo results for the interference measurement. This preflight produced no trial outcomes.

The existing coordination driver's repository setup copies the shelf fixture, and its family argument selects an existing fixture family. Running a five-arm shelf comparison does not exercise a pinned Django tree, its utility suite or its hidden consumer oracle. Rehearse all five arms with the Django adapter and controls before recording the first study attempt.
