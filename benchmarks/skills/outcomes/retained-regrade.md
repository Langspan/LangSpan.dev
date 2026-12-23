# Regrade the transfer and review submissions

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The two artifact ledgers retain only each trial ID, its final tree digest and the exact submitted `solution.py` and `test.py` text. Read the artifact and result ledgers from the same study. Trial IDs are unique within each ledger. The candidate tree is the SHA-256 of the UTF-8 bytes of Python's `json.dumps(files, ensure_ascii=False, sort_keys=True)` with default separators. The digest binds both names and their contents.

Prepare Docker with the pinned Linux arm64 image. The grading commands run offline and require no model account, private study directory or host transcript.

```sh
docker pull rust@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254
cd benchmarks/skills/outcomes
python3 -IB retained_regrade.py transfer --out /tmp/transfer-grades.jsonl
cmp transfer-replay.jsonl /tmp/transfer-grades.jsonl
python3 -IB retained_regrade.py review --out /tmp/review-grades.jsonl
cmp review-replay.jsonl /tmp/review-grades.jsonl
```

The regrader requires all 24 assigned rows and 24 file pairs per study. It rejects missing or duplicated IDs, changes to file bytes and mismatched digests before scoring. The scorer receives the task and files. It executes the protected public, participant and held-out suites in separate disposable containers. The integrity task also checks the reference implementation and three mutants. Fresh component receipts retain the six unittest counters. The grader then compares those receipts' pass flags, aggregate executed test count and overall score with the archived metrics.

For transfer, the script also reconciles the submitted-and-correct delivery outcome. For review, it reconstructs each original clean or defective candidate, checks the initial tree digest and identifies changes to production source. It combines this with the archived submission and write counts to reproduce clean approvals, unnecessary edits and repairs. Those operational counts come from the original host run. Regrading uses the frozen suite again and cannot reveal mistakes shared by the original and repeat graders.
