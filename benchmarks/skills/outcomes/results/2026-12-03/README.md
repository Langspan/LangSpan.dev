# Six engineering tasks on two native hosts

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

**All 48 assigned cells submitted a candidate and passed the hidden task grader.** This includes every instructions-only run. The observable difference was in when agents measured the starting behavior and how much work they spent, with no difference in final task pass rates. The preregistered criterion for flagging a treatment for replication required at least one improved hidden outcome with no worsening and six scored pairs. None of the six adjacent comparisons met that criterion. [Protocol](../../protocol.md) · [Trial records](cells.jsonl)

Each host ran the same performance, concurrency, verification-integrity, architecture, interaction and regression tasks once under each condition. The resolved models were Claude Sonnet 5.5 (`claude-sonnet-5-5`) and Codex `gpt-6.2-sol` at low reasoning. All measured rows identify runner `5bfc11f606cff5ee0496ab52ca054a7121fb2d39`. The 48 submissions contained 46 distinct final file pairs. An offline replay recomputed all 48 tree identities and reproduced every hidden score and check count. Six defective seeds failed and six reference solutions passed. The replay shares the same oracle and executor as the original scoring. [Replay and controls](reproduction.md)

## Two verification rules

For every row below, six of six final candidates were submitted, verified on their exact final bytes and passed the independent score. Elapsed seconds and tokens are totals over six cells. USD is the reported host estimate. A dash means no USD measurement was available.

| Host | Condition | Baseline before first edit | Frozen final check | Repairs | Calls | Elapsed s | Tokens | Tokens per hidden pass | Reported USD |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Claude | Instructions | 0/6 | 6/6 | 0 | 14 | 59.705 | 71,139 | 11,856.5 | 0.236425 |
| Claude | Skills | 0/6 | 6/6 | 0 | 16 | 61.366 | 105,526 | 17,587.7 | 0.360522 |
| Claude | Checkpoints | 5/6 | 6/6 | 0 | 22 | 88.096 | 148,462 | 24,743.7 | 0.507303 |
| Claude | Independent | 6/6 | 6/6 | 0 | 23 | 83.965 | 152,217 | 25,369.5 | 0.509967 |
| Codex | Instructions | 5/6 | 6/6 | 0 | 11 | 89.038 | 150,744 | 25,124.0 | — |
| Codex | Skills | 6/6 | 6/6 | 1 | 12 | 95.284 | 176,790 | 29,465.0 | — |
| Codex | Checkpoints | 6/6 | 6/6 | 1 | 13 | 102.587 | 191,457 | 31,909.5 | — |
| Codex | Independent | 6/6 | 6/6 | 1 | 13 | 96.500 | 191,750 | 31,958.3 | — |

**Observe before editing.** On Claude, adding visible checkpoints to skill guidance coincided with five additional tasks measuring the original fixture before the first write. Concurrency was the single exception in that condition. All six enforced-condition runs observed the baseline. On Codex, integrity was the sole instructions-only case without a baseline observation; every skill, checkpoint and enforced run observed one. The action field measures a successful diagnostic on the original bytes. It cannot establish whether the agent used that observation to select its implementation.

**Verify the final tree.** Every condition on both hosts verified the final bytes, including the 12 instructions-only and 12 skills-only runs. No enforced-condition action was refused for an early write or stale submission. The enforced path recorded compliant behavior in these cells. The pilot observed no actual refusal preventing an incorrect submission. A submission receipt, a passing frozen public check and a hidden task score are separate evidence, even though all three agreed on the final artifacts here.

## Cost, rework and negative findings

For each host, the hidden score was unchanged on all six matched tasks for instructions → skills, skills → checkpoints and checkpoints → independent. Total tokens rose at each step. The corresponding increases over six Claude tasks were 34,387, 42,936 and 3,755 tokens. For Codex they were 26,046, 14,667 and 293. Moving from checkpoints to the enforced condition shortened summed elapsed time by 4.131 seconds on Claude and 6.087 seconds on Codex. These are single observations of each cell; timing differences are not estimates of developer time saved.

Claude reported $1.6142165 across all 75 measured calls. Reported USD per independently passing task ranged from $0.0394 under instructions to $0.0850 under enforcement. Codex reported token counts for all 49 calls and USD for none. All eight condition groups made 11 writes apiece. The runner sets the human-intervention field to zero for its automated action loop. It has no time log for human setup, supervision or grading. These data cannot yield accepted work per unit of total engineering labor.

Three Codex regression cells required one repair each, under skills, checkpoints and enforcement. In every case one of three development tests failed and the single frozen public test passed on those intermediate bytes. The earlier failures reproduced on replay. No other cell registered a repair, provider failure, rejected submission or inconclusive final score. The data preserves evidence of repeated work even though every final score passed. [Replay records](replay.jsonl)

These fixtures produced a ceiling on final quality. Extra baseline observations on Claude are a testable behavior signal. They cannot support a claim that the condition produces better delivered software. The event counts also include work needed to read additional skill and checkpoint context. The protocol does not isolate that context cost from other model behavior. Repeated randomized runs on tasks where the controls sometimes miss a defect would be needed to estimate an outcome difference.

Regenerate every assigned cell, paired contrast, cost subtotal and missing-data count from the public rows:

```sh
python3 -IB benchmarks/skills/outcomes/analysis.py benchmarks/skills/outcomes/results/2026-12-03/cells.jsonl
python3 -IB benchmarks/skills/outcomes/analysis.py benchmarks/skills/outcomes/results/2026-12-03/cells.jsonl --json
```
