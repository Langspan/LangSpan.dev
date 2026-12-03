# Measuring engineering outcomes

Does an agent deliver a change that satisfies a contract an independent checker can exercise? Start with the [four-condition protocol](protocol.md) for the unit of work, assignments, budgets and decision rule. The [audit](audit.md) reproduces false positives in the prior conduct grader and covers all 63 review-dependent principles.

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
