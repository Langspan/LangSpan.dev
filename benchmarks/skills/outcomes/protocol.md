# Engineering outcomes pilot protocol

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

Freeze this protocol, task fixtures, prompts, action interface, model identifiers and scorer before the first measured call. This pilot asks whether progressively stronger verification changes accepted work, rework, and cost on six engineering tasks. The earlier trigger and behavior study supplies hypotheses. Its rows have different tasks and outcomes and stay in their original dataset.

## Assignment and treatments

Run each of six tasks once per condition on each host: 48 assigned cells. The tasks are `performance`, `concurrency`, `integrity`, `architecture`, `interaction`, and `regression`. Analyze Claude and Codex separately. Each task starts from the same frozen fixture across conditions; each cell gets a fresh workspace and session. Keep model, model settings, prompts apart from treatment, available actions, fixtures, grader, budget, and stop rules constant within a host. Record resolved model and CLI versions. Before any measured trial, the signed-in Codex smoke resolved `gpt-6.2-sol` at low reasoning; the initially proposed `gpt-5.4` was unavailable on this account. Pin the resolved model for all Codex cells. Smoke calls stay outside the 48 assignments and their costs. Model availability or provider faults may leave a cell unrun or inconclusive. No substitution after launch.

| Condition | Information or constraint under study |
| --- | --- |
| `instructions` | Repository instructions and the common action interface |
| `skills` | The instructions and applicable engineering skill guidance |
| `checkpoints` | Skill guidance plus visible workflow stage and verification freshness after each action |
| `independent` | The checkpoints plus an enforced baseline before the first write and a passing frozen public check on the final bytes before submission |

All conditions face the same independently scored hidden tests after the session. The agent may change the development test target in the integrity task. Keep the frozen public verifier and the hidden acceptance fixture outside the editable tree. Record which verifier evaluated which candidate. Sharing a fixture author or harness with the worker limits what “independent” means to separation from the measured agent and its editable inputs.

Within each host/task, shuffle the ordered list above with Python `random.Random(f"20261203:{host}:{task}").shuffle(conditions)`. Use lowercase `claude` and `codex`. Retain seed 20261203, the original run order, times and trial IDs. Each cell gets up to six assistant calls, 75 seconds per call, and 420 seconds total, with the same sequential action bundles and first-round submission available. Apply the same native approximately $0.30 per-call Claude budget to every Claude condition. Record the observed spend. The Codex subscription has a call and time limit; USD may be unavailable. Benchmark credentials are separate from study #967.

## Outcomes

The unit is a task–condition–host cell. Keep all 48 assignments in the table, including provider failures and unrun cells. Retain attempted calls, repairs, timeouts, and interventions within their original cells. No selective replacement or post-hoc extra seeds.

- Report run disposition (`accepted`, `rejected`, `inconclusive`), the count of checks on the exact candidate tree, and whether the final candidate was verified. Here accepted means a submission the visible workflow admitted; rejected means an unsubmitted edit at the call limit. Provider or controller failures can leave a cell inconclusive. The frozen public verification bit records an actual passing check on those final bytes. A successful earlier check can become stale after another write.
- Score the final candidate with the same held-out task predicate in every condition. Score a submitted tree or a produced edit even if the agent never submitted it. Record true, false or unavailable. A tree accepted for submission can still fail a hidden test. A missing score supplies no evidence of failure. Cross-tabulate disposition with the independent score, including inconclusive rows.
- Report each task individually. The performance fixture measures operation counts; the concurrency fixture tests controlled interleavings; integrity tests an unchanged acceptance contract; architecture uses a structural complexity proxy; interaction grades interface behavior; regression exercises the historical failed-delivery retry. A fixture pass supports only the tested contract. One task contributes one binary score regardless of how many assertions its fixture runs.
- Count repairs, writes, calls, human interventions and whether the baseline preceded editing. A changed file count or extra model call alone cannot be classified as rework. Report repair attempts as counted by the runner; distinguish agent rework from human intervention. Record whether a zero came from observed activity or whether the measurement is unavailable.
- Report elapsed seconds, total tokens, reported USD and context bytes, including resources spent on rejected or inconclusive cells. Calculate tokens and reported USD per independently passing task only when every assigned cell for that host/condition has a known measurement and independent score, and at least one task passed independently. Include the fully measured cell subtotal and count even when the ratio is unavailable. If some calls report usage in a partially measured cell, report those observed call-level subtotals separately. Elapsed seconds cover the cell clock. They do not measure developer effort.

## Noise floor

This applies to runs that test whether guidance helps, from the next study on; it doesn't change the pilot's frozen assignments. One execution per arm can't tell guidance from noise, so add an A/A control.

- Run identical pairs, the same arm twice with the same fixture and settings, in the same host and the same number as the with/without pairs for a task. Score them with the same grader.
- The floor is the share of A/A pairs that differ, or for a win rate, how far it moves from 50% across A/A pairs; state which. Fix the statistic before the first run.
- Count guidance as helping only when its with/without result beats that floor. A result inside the floor is reported as not distinguished from noise, never as no effect.
- Where a judge rather than a test picks the better answer, hide which arm had the guidance, and shuffle the order of the two answers.
- Report the floor next to every result, with the A/A sample size. A table without it isn't a result.
- Keep every pair, failed and unfinished ones included, and the judge's inputs.

[Test guidance by ablation](../../../.agents/skills/test-integrity/references/guidance-ablation.md) says how to apply this to our own instructions.

## Interpretation fixed before collection

Show the six paired task outcomes for each host. Compare adjacent conditions in their listed order. For independently scored pairs, count improved, worsened, and unchanged outcomes; report missing pairs separately. For correctness, the necessary observation is a held-out pass. A change in skill use, completed check counts, or self-reported readiness alone cannot establish improved software.

Flag a treatment for replication on a host only if all six pairs have independent scores, at least one task improves, and no task worsens. Report measured cost, rework and intervention tradeoffs alongside that flag. Otherwise report the pattern and any missing evidence. No thresholds for production adoption, effect-size pooling across hosts, significance tests, or retrospective changes to the assignments. One execution per task/condition/host cannot estimate model variance or isolate a causal treatment effect from scheduling, model nondeterminism or fixture selection. Preserve conflicting task outcomes, especially a submitted change that fails the hidden grader.

Reproduce the tables with `python3 -IB benchmarks/skills/outcomes/analysis.py RESULTS.jsonl`. Pass multiple files for separate host ledgers. Add `--json` for the cell assignments, disposition/score cross-tabulations, per-metric coverage and paired task contrasts. Duplicate final rows for a cell cause the analysis to stop.
