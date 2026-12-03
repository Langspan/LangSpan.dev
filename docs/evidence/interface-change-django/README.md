# STALE Django verification study

The [protocol](../interface-change-prereg/README.md) freezes 36 paired interface-change tasks, five execution conditions, the task order, grader, budget, stopping rules and decision criteria. The unit of analysis is one task in one condition. An initial execution and a repair belong to the same trial. Two concurrent sessions on an initial execution still count as one attempt.

## Study inputs

| Input | Retained identity |
| --- | --- |
| Original protocol commit | `0e027428` |
| Final pre-run clarification and tested candidate | `882884053ceec664bc965ca916d20953a76046ff` |
| Accepted runner on trunk | `ddc97e0d840fa6a83e519595a26e98c75ffb41be` |
| Git tree shared by tested candidate and accepted runner | `c2ef221f83d6ae8a0c95b15c9a628b6256ec80eb` |
| Study runner Git blob | `7dad2ec55da0dd728e21113d9163f20587c95ccb` |
| Local release binary SHA-256 | `bc9f1881c612a1215f2aad1bd3ffcf5760af08efba1e74a172fca821988969e4` |
| STALE-bench input commit | `f7bc831e4eff08b9652acd893553824636ae3985` |
| Native host and model | Claude Code 2.1.332, `claude-opus-5-5` |
| Django test interpreter | CPython 3.12.11 |

Before the first model call, the unmodified Django target suites passed on all 12 pinned base revisions. Six ran 20 tests, two ran 24, three ran 48 and one ran 17. These controls establish the starting condition for each suite. The [preflight](../interface-change-preflight/README.md) explains the isolated and combined grader predicates. [Runner integration](https://github.com/Langspan/LangSpan.dev/pull/1102) and the [full Linux and macOS check](https://github.com/Langspan/LangSpan.dev/actions/runs/47185014736) identify the reviewed source.

## Reproduction

Check the candidate and accepted commit identities in a clone containing both objects.

```sh
git rev-parse '882884053ceec664bc965ca916d20953a76046ff^{tree}'
git rev-parse 'ddc97e0d840fa6a83e519595a26e98c75ffb41be^{tree}'
git rev-parse ddc97e0d840fa6a83e519595a26e98c75ffb41be:benchmarks/coordination/django_experiment.py
```

The public trial ledger retains the inputs to the frozen statistics. The attempt ledger records the corresponding initial and repair attempts, session budgets, reported usage, numeric provider errors and grader outcomes. A null measurement means that the harness lacked that value. Parallel elapsed time comes from the trial clock. The study measures provider-reported model costs and omits human engineering time.

With access to the private run directory, use the exporter to reconstruct the public rows. It first reconciles every retained trial record and ordered attempt file with the private ledger by run ID. It then compares the frozen statistical summary before and after selecting public fields and stops on any difference. Raw agent messages, check logs and machine paths stay in the private directory.

```sh
python3 -IB benchmarks/coordination/django_evidence.py \
  /path/to/private-run/attempts.jsonl /path/to/new-public-directory
```

The STALE tasks exercise changes to 12 Django helpers, each under three transformations. Inference applies to the frozen tasks, agent configuration and single execution of each task-condition pair. A notice received measures delivery. Attribution of a changed decision requires separate evidence.
