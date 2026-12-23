# Measuring engineering outcomes

`test_controller.py`, `hosts.py` and `trial.py` are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

Does an agent deliver a change that satisfies a contract an independent checker can exercise? Start with the [four-condition protocol](protocol.md) for the unit of work, assignments, budgets and decision rule. The [audit](audit.md) reproduces false positives in the prior conduct grader and covers all 63 review-dependent principles.

## Findings from December 3

- In the [four-condition comparison](results/2026-12-03/README.md), all 48 agents delivered changes that passed independent checks. On Claude the original measurement preceded editing on 0/6 tasks with instructions, 0/6 with skills, 5/6 with visible checkpoints and 6/6 with enforced checkpoints. Every final tree passed a fresh check in every arm. The three failed intermediate checks and subsequent repairs remain in the ledger.
- In the [transfer comparison](transfer-results.md), all 24 candidates passed. Supplying the initial observation automatically reduced Codex from 12 calls to six and from 164,059 to 82,703 tokens across its six tasks. Claude went from 19 to 23 calls and from 93,569 to 115,955 tokens. Its reported estimate rose from $0.291 to $0.373. Codex supplied no dollar figure. A blanket preflight policy would spend more on one measured host.
- In the [review comparison](review-results.md), both arms repaired all six publicly green defective submissions. Each arm also edited two of six already-correct submissions. Supplying a reference comparison automatically left that unnecessary work measurable.

The performance and simplification playbooks now put the original-tree and final-tree checks before their reading lists. The primary trial evaluated controller-visible checkpoints with the frozen earlier skill text. The edited playbooks in an ordinary interactive session remain unmeasured.

For a change to the harness, test the smallest intervention at the decision it is intended to improve. A baseline recorded by the controller supplies evidence even when the agent never requested it. Keep agent-requested and automatic checks distinguishable. Use a fresh candidate corpus when changing the intervention, and retain ties and regressions. The experiments cover small Python contracts under a mediated interface. They do not estimate production defect rates, human time saved or model behavior on an unfamiliar Rust checkout.

## Recover the frozen revisions

A shallow clone or a squash merge can omit the individual experiment commits.
Fetch the research PR head to reproduce the primary, transfer and review runners
at `5bfc11f6`, `6afb16ea` and `03bc545a` respectively.

```sh
git fetch origin refs/pull/1133/head:refs/remotes/origin/study-1133
```

## Reproduce the controls

From the repository root, run the fast controls on the repository-owned defective seeds, reference solutions and known mutations.

```sh
python3 -IB benchmarks/skills/outcomes/test_fixtures.py
```

The same controls run in the Rust engineering-knowledge test target. Never run a participant's solution directly on the host. The controller launches a fresh offline Docker container for each candidate probe. Its image must be available locally and contain Python. The original run used the pinned image on arm64.

```sh
docker pull rust@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254
python3 -B benchmarks/skills/outcomes/test_controller.py
```

These controls exercise a refused first edit, stale verification after an edit, a zero-test observation, a runtime failure, and attempts to read a protected file, write files or reach the network from candidate code. The primary grader compares externally held expectations with returned observations. The follow-up suites mount their read-only test cases inside the scoring container after the participant session ends. The stimulus and candidate share a Python interpreter inside each container. Deliberate forgery by hostile submissions remains outside the demonstrated assurance.

## Run a fresh model trial

Use a separate checkout at the recorded runner revision. The two model adapters require macOS, Docker and a signed-in native CLI. First run its confinement control. Then choose a fresh output directory for the new experiment. The command below starts four paid or subscription-backed Codex cells on the performance task.

```sh
python3 -B benchmarks/skills/outcomes/hosts.py --check-isolation codex
python3 -B benchmarks/skills/outcomes/trial.py --host codex --task performance --out /tmp/langspan-new-trial
```

Use `--host claude` for Claude Code. Each host works on the same synthetic task files through a text action interface. Native discovery, free-form shell workflows, production Rust changes and human review are outside this comparison. A successful submission records the controller's decision. A passing independent score records the tested behavior. Report accepted work only where both occurred on a changed candidate. The run ledger records missing provider measurements separately from observed zeroes.
