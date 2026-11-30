# Coordination benchmark results

Every trial ran real agent sessions; the agents and models are listed under Versions.

## Trials

Every trial is listed, refused, failed and timed out included. Tokens are input (uncached) / cache read / cache write / output, from the host's own usage report, before any repair.

| Trial | Status | Excluded | Combined build | Tasks accepted | Stale-name writes admitted | Last stale caller fixed (s) | Tokens | Turns | Elapsed (s) | Repair | Tokens per accepted task | Time to a correct result (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| private_decision-n2-s1-langspan | succeeded | no | passed | 2 of 2 | 0 | 19.8 | 38 / 252607 / 25391 / 7678 | 28 | 72.8 | not_needed | 142857 | 72.8 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s2-langspan | succeeded | no | passed | 2 of 2 | 0 | 14.1 | 38 / 267305 / 19914 / 9318 | 32 | 46.2 | not_needed | 148288 | 46.2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s3-langspan | succeeded | no | passed | 2 of 2 | 0 | 13.1 | 40 / 294813 / 23130 / 9646 | 31 | 48.8 | not_needed | 163814 | 48.8 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s4-langspan | succeeded | no | passed | 2 of 2 | unknown | not measured | 48 / 343196 / 20680 / 9326 | 31 | 69.2 | not_needed | 186625 | 69.2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s5-langspan | succeeded | no | passed | 2 of 2 | unknown | not measured | 40 / 279267 / 18538 / 8424 | 27 | 53.6 | not_needed | 153134 | 53.6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s1-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 110 / 835410 / 58447 / 20241 | 81 | 77 | not_needed | 182842 | 77 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s2-langspan | succeeded | no | passed | 5 of 5 | 2 | 20.3 | 126 / 1016636 / 63897 / 22438 | 86 | 51 | not_needed | 220619 | 51 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s3-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 104 / 775791 / 55456 / 20091 | 75 | 49.2 | not_needed | 170288 | 49.2 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s4-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 108 / 829847 / 61428 / 20436 | 80 | 62.7 | not_needed | 182364 | 62.7 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s5-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 102 / 752711 / 55430 / 18090 | 68 | 76.6 | not_needed | 165267 | 76.6 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |

## Conditions

Excluded trials are counted and add nothing else. Combined build passed is before any repair; a correct result may follow a repair. Tasks accepted is before any repair too. A count is its sum over the compared trials, then the trials with at least one. Intervals are Wilson 95% intervals.

| Agent | Family | N | Stagger (s) | Arm | Trials | Excluded | Combined build passed | Correct results | Stale-name writes admitted | Last stale caller fixed (s) | Tokens, run | Tokens, repair | Tokens, total | Tokens per accepted task | Time to a correct result (s) | Tasks accepted | Elapsed (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| claude-code | private_decision | 2 | 0 | langspan | 5 | none | 5 of 5 (0.566 to 1.000) | 5 of 5 (0.566 to 1.000) | unknown | 19.8, 14.1, 13.1 | 204 / 1437188 / 107653 / 44392 | 0 / 0 / 0 / 0 | 204 / 1437188 / 107653 / 44392 | 158944 | 72.8, 46.2, 48.8, 69.2, 53.6 | 10 of 10 | 72.8, 46.2, 48.8, 69.2, 53.6 | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| claude-code | private_decision | 5 | 0 | langspan | 5 | none | 5 of 5 (0.566 to 1.000) | 5 of 5 (0.566 to 1.000) | unknown | 20.3 | 550 / 4210395 / 294658 / 101296 | 0 / 0 / 0 / 0 | 550 / 4210395 / 294658 / 101296 | 184276 | 77, 51, 49.2, 62.7, 76.6 | 25 of 25 | 77, 51, 49.2, 62.7, 76.6 | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0 | 0 | not applicable | not applicable | not applicable | not applicable |

No result here is a LangSpan advantage unless the counts above show it.

## Versions and seeds

- Agent CLI: 2.1.332 (Claude Code)
- Requested model: unknown
- Models: claude-opus-5-5
- LangSpan commit: c17db3403f3d2bf0ca38785c2fa02ca8a15f82b3-dirty
- LangSpan binary SHA-256: fe5428017fd782ed3b761955e7065a60ab26929bd8e8dbbe4bc12b1def3857fd
- Git: git version 2.56.0
- Python: 3.15.2
- Seeds: 1, 2, 3, 4, 5
