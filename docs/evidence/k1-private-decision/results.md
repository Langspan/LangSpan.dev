# Coordination benchmark results

Every trial ran real agent sessions; the agents and models are listed under Versions.

## Trials

Every trial is listed, refused, failed and timed out included. Tokens are input (uncached) / cache read / cache write / output, from the host's own usage report, before any repair.

| Trial | Status | Excluded | Combined build | Tasks accepted | Stale-name writes admitted | Last stale caller fixed (s) | Tokens | Turns | Elapsed (s) | Repair | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| private_decision-n2-s1-awareness_only | succeeded | no | failed | 1 of 2 | 1 | 1 unfixed | 22 / 109188 / 15339 / 7469 | 18 | 41.4 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s1-langspan | succeeded | no | passed | 2 of 2 | 0 | 13.5 | 38 / 257130 / 25998 / 7918 | 30 | 59.5 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s1-worktrees | succeeded | no | failed | 1 of 2 | 0 | 1 unfixed | 26 / 125713 / 15933 / 5641 | 23 | 38.4 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s2-awareness_only | succeeded | no | failed | 1 of 2 | 0 | 1 unfixed | 30 / 174076 / 18928 / 8205 | 23 | 51.4 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s2-langspan | succeeded | no | passed | 2 of 2 | unknown | not measured | 40 / 276181 / 18932 / 8086 | 28 | 67 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s2-worktrees | succeeded | no | failed | 1 of 2 | 0 | 1 unfixed | 26 / 137521 / 15252 / 6062 | 21 | 44.2 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s3-awareness_only | succeeded | no | failed | 1 of 2 | 1 | 1 unfixed | 26 / 152721 / 19792 / 8443 | 21 | 46.1 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s3-langspan | succeeded | no | passed | 2 of 2 | 0 | 8.2 | 38 / 258420 / 18203 / 8115 | 29 | 62.5 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s3-worktrees | succeeded | no | failed | 1 of 2 | 0 | 1 unfixed | 28 / 148296 / 16556 / 6622 | 24 | 46.1 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s4-awareness_only | succeeded | no | failed | 1 of 2 | 0 | 1 unfixed | 26 / 136412 / 16361 / 7810 | 24 | 51.5 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s4-langspan | succeeded | no | passed | 2 of 2 | 1 | 9.7 | 36 / 248964 / 17378 / 7306 | 25 | 49.9 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s4-worktrees | succeeded | no | failed | 1 of 2 | 0 | 1 unfixed | 24 / 118937 / 14740 / 6195 | 21 | 45.7 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s5-awareness_only | succeeded | no | failed | 1 of 2 | 1 | 1 unfixed | 26 / 135387 / 16310 / 6869 | 21 | 43.4 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s5-langspan | succeeded | no | passed | 2 of 2 | 1 | 16.5 | 38 / 276372 / 20224 / 8125 | 28 | 63.2 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n2-s5-worktrees | succeeded | no | failed | 1 of 2 | 1 | 1 unfixed | 32 / 165230 / 15873 / 7014 | 26 | 48.1 | ran: passed | 1 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s1-awareness_only | succeeded | no | failed | 1 of 5 | 2 | 4 unfixed | 66 / 364500 / 43694 / 17808 | 49 | 53.6 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s1-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 96 / 707713 / 54546 / 19041 | 71 | 64.7 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s1-worktrees | succeeded | no | failed | 1 of 5 | 4 | 4 unfixed | 86 / 428933 / 36475 / 15584 | 64 | 50.6 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s2-awareness_only | succeeded | no | failed | 1 of 5 | 1 | 4 unfixed | 78 / 427724 / 42068 / 17297 | 60 | 51 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s2-langspan | succeeded | no | passed | 5 of 5 | 0 | 12.4 | 102 / 755909 / 55968 / 17823 | 70 | 61 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s2-worktrees | succeeded | no | failed | 1 of 5 | 1 | 4 unfixed | 78 / 380832 / 34112 / 13970 | 61 | 46.6 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s3-awareness_only | succeeded | no | failed | 1 of 5 | 4 | 4 unfixed | 70 / 394425 / 44815 / 20914 | 53 | 52 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s3-langspan | succeeded | no | passed | 5 of 5 | 2 | 16.6 | 100 / 746384 / 56057 / 18107 | 69 | 60 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s3-worktrees | succeeded | no | failed | 1 of 5 | 3 | 4 unfixed | 78 / 388965 / 36999 / 16587 | 59 | 44 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s4-awareness_only | succeeded | no | failed | 1 of 5 | 2 | 4 unfixed | 68 / 352540 / 37640 / 15869 | 51 | 51.2 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s4-langspan | succeeded | no | passed | 5 of 5 | 2 | 13.8 | 100 / 737272 / 55433 / 18445 | 68 | 61.2 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s4-worktrees | succeeded | no | failed | 1 of 5 | 1 | 4 unfixed | 76 / 366948 / 35011 / 13993 | 60 | 43 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s5-awareness_only | succeeded | no | failed | 1 of 5 | 4 | 4 unfixed | 62 / 330881 / 40541 / 18286 | 46 | 50.5 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s5-langspan | succeeded | no | passed | 5 of 5 | unknown | not measured | 106 / 777656 / 54152 / 19406 | 74 | 59.9 | not_needed | 0 | 0 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| private_decision-n5-s5-worktrees | succeeded | no | failed | 1 of 5 | 4 | 4 unfixed | 84 / 426202 / 37067 / 15160 | 64 | 43.6 | ran: passed | 4 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |

## Conditions

Excluded trials are counted and add nothing else. Combined build passed is before any repair; a correct result may follow a repair. Tasks accepted is before any repair too. A count is its sum over the compared trials, then the trials with at least one. Intervals are Wilson 95% intervals.

| Agent | Family | N | Stagger (s) | Arm | Trials | Excluded | Combined build passed | Correct results | Stale-name writes admitted | Last stale caller fixed (s) | Tokens, run | Tokens, repair | Tokens, total | Tasks accepted | Elapsed (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| claude-code | private_decision | 2 | 0 | awareness_only | 5 | none | 0 of 5 (0.000 to 0.434) | 5 of 5 (0.566 to 1.000) | 3 | none stale, none stale, none stale, none stale, none stale (5 unfixed) | 130 / 707784 / 86730 / 38796 | 62 / 301082 / 27893 / 6673 | 192 / 1008866 / 114623 / 45469 | 5 of 10 | 41.4, 51.4, 46.1, 51.5, 43.4 | 5, in 5 of 5 (0.566 to 1.000) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| claude-code | private_decision | 2 | 0 | langspan | 5 | none | 5 of 5 (0.566 to 1.000) | 5 of 5 (0.566 to 1.000) | unknown | 13.5, 8.2, 9.7, 16.5 | 190 / 1317067 / 100735 / 39550 | 0 / 0 / 0 / 0 | 190 / 1317067 / 100735 / 39550 | 10 of 10 | 59.5, 67, 62.5, 49.9, 63.2 | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| claude-code | private_decision | 2 | 0 | worktrees | 5 | none | 0 of 5 (0.000 to 0.434) | 5 of 5 (0.566 to 1.000) | 1 | none stale, none stale, none stale, none stale, none stale (5 unfixed) | 136 / 695697 / 78354 / 31534 | 60 / 298855 / 30483 / 7777 | 196 / 994552 / 108837 / 39311 | 5 of 10 | 38.4, 44.2, 46.1, 45.7, 48.1 | 5, in 5 of 5 (0.566 to 1.000) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| claude-code | private_decision | 5 | 0 | awareness_only | 5 | none | 0 of 5 (0.000 to 0.434) | 5 of 5 (0.566 to 1.000) | 13 | none stale, none stale, none stale, none stale, none stale (5 unfixed) | 344 / 1870070 / 208758 / 90174 | 70 / 435138 / 48605 / 10859 | 414 / 2305208 / 257363 / 101033 | 5 of 25 | 53.6, 51, 52, 51.2, 50.5 | 20, in 5 of 5 (0.566 to 1.000) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| claude-code | private_decision | 5 | 0 | langspan | 5 | none | 5 of 5 (0.566 to 1.000) | 5 of 5 (0.566 to 1.000) | unknown | 12.4, 16.6, 13.8 | 504 / 3724934 / 276156 / 92822 | 0 / 0 / 0 / 0 | 504 / 3724934 / 276156 / 92822 | 25 of 25 | 64.7, 61, 60, 61.2, 59.9 | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0 | 0 | not applicable | not applicable | not applicable | not applicable |
| claude-code | private_decision | 5 | 0 | worktrees | 5 | none | 0 of 5 (0.000 to 0.434) | 5 of 5 (0.566 to 1.000) | 13 | none stale, none stale, none stale, none stale, none stale (5 unfixed) | 402 / 1991880 / 179664 / 75294 | 78 / 532399 / 60920 / 16321 | 480 / 2524279 / 240584 / 91615 | 5 of 25 | 50.6, 46.6, 44, 43, 43.6 | 20, in 5 of 5 (0.566 to 1.000) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | 0, in 0 of 5 (0.000 to 0.434) | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |

No result here is a LangSpan advantage unless the counts above show it.

## Versions and seeds

- Agent CLI: 2.1.332 (Claude Code)
- Requested model: unknown
- Models: claude-opus-5-5
- LangSpan commit: 0c32b413fe02140997de93b9be138fdee25d2587
- LangSpan binary SHA-256: 58f83957428076120b83579b4c5520383c13e15b711043328bc0587d6cc1e283, unknown
- Git: git version 2.56.0
- Python: 3.15.2
- Seeds: 1, 2, 3, 4, 5
