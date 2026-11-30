# Coordination benchmark results

Every trial ran real agent sessions; the agents and models are listed under Versions.

## Trials

Every trial is listed, refused, failed and timed out included. Tokens are input (uncached) / cache read / cache write / output, from the host's own usage report, before any repair.

| Trial | Status | Excluded | Combined build | Tasks accepted | Stale-name writes admitted | Last stale caller fixed (s) | Tokens | Turns | Elapsed (s) | Repair | Tokens per accepted task | Time to a correct result (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| private_decision-n2-s1-langspan | setup_failed | no | unknown | unknown | unknown | not measured | unknown | unknown | unknown | not_run | unknown | none | unknown | 0 | unknown | unknown | unknown | unknown | unknown | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s2-langspan | succeeded | no | passed | 2 of 2 | 0 | 16.6 | 34 / 231497 / 26161 / 8104 | 29 | 55.9 | not_needed | 132898 | 55.9 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s3-langspan | succeeded | no | passed | 2 of 2 | unknown | not measured | 38 / 265553 / 18237 / 8111 | 27 | 44.6 | not_needed | 145970 | 44.6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s4-langspan | succeeded | no | passed | 2 of 2 | 0 | 17.3 | 38 / 284431 / 22028 / 8561 | 28 | 56.1 | not_needed | 157529 | 56.1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s5-langspan | succeeded | no | passed | 2 of 2 | 0 | 10.2 | 38 / 259927 / 18798 / 8207 | 30 | 59.7 | not_needed | 143485 | 59.7 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s1-langspan | succeeded | no | passed | 2 of 2 | 0 | 13.1 | 40 / 272917 / 18687 / 7625 | 34 | 43.5 | not_needed | 149634 | 43.5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s1-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 118 / 955334 / 65250 / 20579 | 81 | 68.5 | not_needed | 208256 | 68.5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s2-langspan | succeeded | no | passed | 5 of 5 | 0 | 18.2 | 102 / 783361 / 59186 / 19821 | 74 | 62.6 | not_needed | 172494 | 62.6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s3-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 96 / 706484 / 56572 / 20011 | 70 | 47.5 | not_needed | 156633 | 47.5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s4-langspan | succeeded | no | passed | 5 of 5 | 1 | 20.4 | 120 / 951068 / 61903 / 21139 | 80 | 63.1 | not_needed | 206846 | 63.1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s5-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 106 / 808739 / 59268 / 20624 | 76 | 56.4 | not_needed | 177747 | 56.4 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |

## Conditions

Excluded trials are counted and add nothing else. Combined build passed is before any repair; a correct result may follow a repair. Tasks accepted is before any repair too. A count is its sum over the compared trials, then the trials with at least one. Intervals are Wilson 95% intervals.

| Agent | Family | N | Stagger (s) | Arm | Trials | Excluded | Combined build passed | Correct results | Stale-name writes admitted | Last stale caller fixed (s) | Tokens, run | Tokens, repair | Tokens, total | Tokens per accepted task | Time to a correct result (s) | Tasks accepted | Elapsed (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| claude-code | private_decision | 2 | 0 | langspan | 6 | none | 5 of 6 (0.436 to 0.970) | 5 of 6 (0.436 to 0.970) | unknown | 16.6, 17.3, 10.2, 13.1 | unknown | unknown | unknown | unknown | none, 55.9, 44.6, 56.1, 59.7, 43.5 | unknown | unknown, 55.9, 44.6, 56.1, 59.7, 43.5 | unknown | 0, in 0 of 6 (0.000 to 0.390) | unknown | unknown | unknown | unknown | unknown | not applicable | not applicable | not applicable | not applicable |
| claude-code | private_decision | 5 | 0 | langspan | 5 | none | 5 of 5 (0.566 to 1.000) | 5 of 5 (0.566 to 1.000) | unknown | 18.2, 20.4 | 542 / 4204986 / 302179 / 102174 | 0 / 0 / 0 / 0 | 542 / 4204986 / 302179 / 102174 | 184395 | 68.5, 62.6, 47.5, 63.1, 56.4 | 25 of 25 | 68.5, 62.6, 47.5, 63.1, 56.4 | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0 | 0 | not applicable | not applicable | not applicable | not applicable |

No result here is a LangSpan advantage unless the counts above show it.

## Versions and seeds

- Agent CLI: 2.1.332 (Claude Code), unknown
- Requested model: unknown
- Models: claude-opus-5-5
- LangSpan commit: a32d7bb56c1b9b242513824800d6759ed3ebcae6-dirty
- LangSpan binary SHA-256: c08c445b5ba462564d449c4f3226b754c5d0877bf9febf0c723954e39d655084
- Git: git version 2.56.0, unknown
- Python: 3.15.2
- Seeds: 1, 2, 3, 4, 5
