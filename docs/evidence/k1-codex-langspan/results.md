# Coordination benchmark results

Every trial ran real agent sessions; the agents and models are listed under Versions.

## Trials

Every trial is listed, refused, failed and timed out included. Tokens are input (uncached) / cache read / cache write / output, from the host's own usage report, before any repair.

| Trial | Status | Excluded | Combined build | Tasks accepted | Stale-name writes admitted | Last stale caller fixed (s) | Tokens | Turns | Elapsed (s) | Repair | Tokens per accepted task | Time to a correct result (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| private_decision-n2-s1-langspan | succeeded | no | passed | 2 of 2 | unknown | not measured | 43459 / 588544 / 0 / 3094 | unknown | 55.5 | not_needed | 317548 | 55.5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s1-langspan_shared | succeeded | no | passed | 2 of 2 | unknown | not measured | 43128 / 750848 / 0 / 2631 | unknown | 65.5 | not_needed | 398304 | 65.5 | 0 | 0 | unknown | 0 | 0 | 0 | 0 | 3 | 0 | 0 | 57.5 |

## Conditions

Excluded trials are counted and add nothing else. Combined build passed is before any repair; a correct result may follow a repair. Tasks accepted is before any repair too. A count is its sum over the compared trials, then the trials with at least one. Intervals are Wilson 95% intervals.

| Agent | Family | N | Stagger (s) | Arm | Trials | Excluded | Combined build passed | Correct results | Stale-name writes admitted | Last stale caller fixed (s) | Tokens, run | Tokens, repair | Tokens, total | Tokens per accepted task | Time to a correct result (s) | Tasks accepted | Elapsed (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| codex | private_decision | 2 | 0 | langspan | 1 | none | 1 of 1 (0.207 to 1.000) | 1 of 1 (0.207 to 1.000) | unknown | none | 43459 / 588544 / 0 / 3094 | 0 / 0 / 0 / 0 | 43459 / 588544 / 0 / 3094 | 317548 | 55.5 | 2 of 2 | 55.5 | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| codex | private_decision | 2 | 0 | langspan_shared | 1 | none | 1 of 1 (0.207 to 1.000) | 1 of 1 (0.207 to 1.000) | unknown | none | 43128 / 750848 / 0 / 2631 | 0 / 0 / 0 / 0 | 43128 / 750848 / 0 / 2631 | 398304 | 65.5 | 2 of 2 | 65.5 | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | unknown | 0, in 0 of 1 (0.000 to 0.793) | 0, in 0 of 1 (0.000 to 0.793) | 0 | 0 | 3 | 0 | 0 | 57.5 |

No result here is a LangSpan advantage unless the counts above show it.

## Versions and seeds

- Agent CLI: codex-cli 0.172.0
- Requested model: unknown
- Models: none
- LangSpan commit: 2df53f2b826d04fc566f6b8d34fc5c089283756e-dirty
- LangSpan binary SHA-256: a706a4ca93c74ab55ec3dd8105524a9efad9dfaa32ea432b0c1af73c80306e6a
- Git: git version 2.56.0
- Python: 3.15.2
- Seeds: 1
