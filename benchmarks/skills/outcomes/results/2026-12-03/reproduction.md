# Replaying the primary engineering outcomes

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

All 48 assigned cells produced a submitted tree. The independent replay reproduced the original score and check count on every cell. The 48 submissions contained 46 distinct final file pairs. Each submission ran separately, including the ones with identical bytes. All 48 passed the frozen final oracle.

Three intermediate checks failed. In the Codex regression task under skills, checkpoints and independent verification, each development suite ran three tests and failed one. The unchanged public suite ran one test and passed. Replaying each earlier tree reproduced those counts. All three final trees subsequently passed. No primary cell had an inconclusive final score. The six defective seeds failed the oracle, and the six reference solutions passed.

## Records

- `cells.jsonl` records the 48 original observed result rows, with model identity, repairs, counts, time, context size and usage. A missing provider-reported USD amount remains null.
- `artifacts.jsonl` records 222 actions and 88 writes to synthetic solution and test files. Begin with the fixture's original source and test. Apply the ordered edits and verify the tree digest after every action. Verify receipts carry six ordered unittest counters: tests run, failures, errors, skipped, expected failures and unexpected successes. Public diagnostic text is reduced to its outcome category. The retained material contains no raw host exchanges, credentials, usernames or checkout paths.
- `replay.jsonl` carries each final tree digest, fresh acceptance result and check count, and the reproduced counters for any earlier failed verification.
- `controls.jsonl` carries the twelve seed and reference control results. These controls challenge the grader. They are separate from agent trial denominators.

All original rows identify controller revision `5bfc11f606cff5ee0496ab52ca054a7121fb2d39`. Each tree digest is SHA-256 of the UTF-8 encoding of Python's `json.dumps(files, ensure_ascii=False, sort_keys=True)`, including its default spaces. The two keys are `solution.py` and `test.py`.

## Repeat without a model or provider account

Use Docker with the frozen Linux arm64 image available locally. From the repository root:

```sh
docker pull rust@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254
cd benchmarks/skills/outcomes
python3 -IB replay.py --workers 2 --out /tmp/primary-replay.jsonl
cmp results/2026-12-03/replay.jsonl /tmp/primary-replay.jsonl
python3 -IB replay.py --controls --out /tmp/primary-controls.jsonl
cmp results/2026-12-03/controls.jsonl /tmp/primary-controls.jsonl
(cd results/2026-12-03 && shasum -a 256 -c SHA256SUMS)
```

The rerun uses no network and no model calls. The controller reconstructs and checks the bytes, shuffles the grading order with a fixed seed, and passes only task identity and submitted files into the scoring function. Each stimulus runs in a fresh, read-only, network-disabled container. Expected values stay in the controller. After scoring, the controller compares results with the archived labels. The experiment runner and replayer share the original oracle and executor, so agreement checks reproducibility under that oracle. A shared grader defect can survive both passes.
