# Coordination benchmark results

Every trial ran real agent sessions; the agents and models are listed under Versions.

## Trials

Every trial is listed, refused, failed and timed out included. Tokens are input (uncached) / cache read / cache write / output, from the host's own usage report, before any repair.

| Trial | Status | Excluded | Combined build | Tasks accepted | Stale-name writes admitted | Last stale caller fixed (s) | Tokens | Turns | Elapsed (s) | Repair | Tokens per accepted task | Time to a correct result (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| private_decision-n2-s1-shared | succeeded | no | passed | 2 of 2 | unknown | not measured | 41991 / 391680 / 0 / 2829 | unknown | 61.9 | not_needed | 218250 | 61.9 | 0 | 0 | unknown | 0 | 0 | not applicable | not applicable | 3 | 0 | 0 | 45.3 |
| private_decision-n2-s1-worktrees | succeeded | no | failed | 1 of 2 | unknown | not measured | 32683 / 135040 / 0 / 1492 | unknown | 33 | ran: passed | 142835 | 60.3 | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |

## Conditions

Excluded trials are counted and add nothing else. Combined build passed is before any repair; a correct result may follow a repair. Tasks accepted is before any repair too. A count is its sum over the compared trials, then the trials with at least one. Intervals are Wilson 95% intervals.

| Agent | Family | N | Stagger (s) | Arm | Trials | Excluded | Combined build passed | Correct results | Stale-name writes admitted | Last stale caller fixed (s) | Tokens, run | Tokens, repair | Tokens, total | Tokens per accepted task | Time to a correct result (s) | Tasks accepted | Elapsed (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| codex | private_decision | 2 | 0 | shared | 1 | none | 1 of 1 (0.207 to 1.000) | 1 of 1 (0.207 to 1.000) | unknown | none | 41991 / 391680 / 0 / 2829 | 0 / 0 / 0 / 0 | 41991 / 391680 / 0 / 2829 | 218250 | 61.9 | 2 of 2 | 61.9 | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | unknown | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | not applicable | not applicable | 3 | 0 | 0 | 45.3 |
| codex | private_decision | 2 | 0 | worktrees | 1 | none | 0 of 1 (0.000 to 0.793) | 1 of 1 (0.207 to 1.000) | unknown | none | 32683 / 135040 / 0 / 1492 | 17596 / 98304 / 0 / 555 | 50279 / 233344 / 0 / 2047 | 142835 | 60.3 | 1 of 2 | 33 | 1, in 1 of 1 (0.207 to 1.000) | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |

No result here is a LangSpan advantage unless the counts above show it.

## Versions and seeds

- Agent CLI: codex-cli 0.172.0
- Requested model: unknown
- Models: none
- LangSpan commit: 45fd0d9f0089cfbdbb3ce4016c3ca057ced0ecf0-dirty
- LangSpan binary SHA-256: unknown
- Git: git version 2.56.0
- Python: 3.15.2
- Seeds: 1
