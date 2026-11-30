# Coordination benchmark results

Every trial ran real agent sessions; the agents and models are listed under Versions.

## Trials

Every trial is listed, refused, failed and timed out included. Tokens are input (uncached) / cache read / cache write / output, from the host's own usage report, before any repair.

| Trial | Status | Excluded | Combined build | Tasks accepted | Stale-name writes admitted | Last stale caller fixed (s) | Tokens | Turns | Elapsed (s) | Repair | Tokens per accepted task | Time to a correct result (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| same_file_edits-n2-s1-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 36 / 216427 / 19575 / 4559 | 23 | 38.9 | not_needed | 120298 | 38.9 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 4 | 0 | 0 | 26.3 |
| same_file_edits-n2-s1-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 24 / 105776 / 12408 / 4006 | 17 | 27.8 | not_needed | 61107 | 27.8 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s10-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 42 / 265967 / 13223 / 5268 | 29 | 46.4 | not_needed | 142250 | 46.4 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 4 | 0 | 0 | 31.2 |
| same_file_edits-n2-s10-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 24 / 112052 / 11309 / 3851 | 18 | 29.7 | not_needed | 63618 | 29.7 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s2-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 38 / 229223 / 10936 / 3630 | 22 | 37.8 | not_needed | 121914 | 37.8 | 0 | 0 | unknown | 0 | 0 | 0 | 0 | 4 | 0 | 0 | 29.3 |
| same_file_edits-n2-s2-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 26 / 115852 / 9580 / 3355 | 19 | 24.8 | not_needed | 64406 | 24.8 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s3-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 36 / 219228 / 12034 / 4537 | 22 | 41.9 | not_needed | 117918 | 41.9 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 4 | 0 | 0 | 32.1 |
| same_file_edits-n2-s3-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 26 / 116042 / 9344 / 3616 | 18 | 26.2 | not_needed | 64514 | 26.2 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s4-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 34 / 211964 / 12698 / 4673 | 24 | 42 | not_needed | 114684 | 42 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 4 | 0 | 0 | 32 |
| same_file_edits-n2-s4-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 28 / 125257 / 9844 / 4042 | 19 | 28.3 | not_needed | 69586 | 28.3 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s5-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 32 / 191860 / 11180 / 4398 | 21 | 40.2 | not_needed | 103735 | 40.2 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 4 | 0 | 0 | 32.3 |
| same_file_edits-n2-s5-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 28 / 122287 / 9224 / 3676 | 17 | 32.3 | not_needed | 67608 | 32.3 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s6-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 36 / 230160 / 13447 / 4470 | 25 | 39.3 | not_needed | 124056 | 39.3 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 3 | 0 | 0 | 34.3 |
| same_file_edits-n2-s6-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 26 / 124279 / 11975 / 3753 | 20 | 25.6 | not_needed | 70016 | 25.6 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s7-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 34 / 206563 / 11373 / 3816 | 22 | 33.7 | not_needed | 110893 | 33.7 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 4 | 0 | 0 | 22.9 |
| same_file_edits-n2-s7-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 26 / 124924 / 10984 / 3452 | 17 | 27.4 | not_needed | 69693 | 27.4 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s8-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 56 / 379801 / 15199 / 6107 | 33 | 61.3 | not_needed | 200582 | 61.3 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 4 | 0 | 0 | 36.3 |
| same_file_edits-n2-s8-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 26 / 122203 / 10972 / 3444 | 19 | 26.7 | not_needed | 68322 | 26.7 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |
| same_file_edits-n2-s9-langspan_shared | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 30 / 186620 / 12653 / 4259 | 22 | 37 | not_needed | 101781 | 37 | 0 | 0 | unknown | 0 | 0 | 1 | 1 | 3 | 0 | 0 | 30.3 |
| same_file_edits-n2-s9-worktrees | succeeded | no | passed | 2 of 2 | not_applicable | not measured | 26 / 113265 / 8469 / 2920 | 17 | 23.2 | not_needed | 62340 | 23.2 | 0 | 0 | 0 | 0 | 0 | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |

## Conditions

Excluded trials are counted and add nothing else. Combined build passed is before any repair; a correct result may follow a repair. Tasks accepted is before any repair too. A count is its sum over the compared trials, then the trials with at least one. Intervals are Wilson 95% intervals.

| Agent | Family | N | Stagger (s) | Arm | Trials | Excluded | Combined build passed | Correct results | Stale-name writes admitted | Last stale caller fixed (s) | Tokens, run | Tokens, repair | Tokens, total | Tokens per accepted task | Time to a correct result (s) | Tasks accepted | Elapsed (s) | Semantic conflicts | Merge conflicts | Duplicate work | Stops | Questions | Writes held | Saved after a hold | Push attempts | Push rejections | Push retries | All landed after (s) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| claude-code | same_file_edits | 2 | 0 | langspan_shared | 10 | none | 10 of 10 (0.722 to 1.000) | 10 of 10 (0.722 to 1.000) | unknown | none | 374 / 2337813 / 132318 / 45717 | 0 / 0 / 0 / 0 | 374 / 2337813 / 132318 / 45717 | 125811 | 38.9, 46.4, 37.8, 41.9, 42, 40.2, 39.3, 33.7, 61.3, 37 | 20 of 20 | 38.9, 46.4, 37.8, 41.9, 42, 40.2, 39.3, 33.7, 61.3, 37 | 0, in 0 of 10 (0.000 to 0.278) | 0, in 0 of 10 (0.000 to 0.278) | unknown | 0, in 0 of 10 (0.000 to 0.278) | 0, in 0 of 10 (0.000 to 0.278) | 9 | 9 | 38 | 0 | 0 | 26.3, 31.2, 29.3, 32.1, 32, 32.3, 34.3, 22.9, 36.3, 30.3 |
| claude-code | same_file_edits | 2 | 0 | worktrees | 10 | none | 10 of 10 (0.722 to 1.000) | 10 of 10 (0.722 to 1.000) | unknown | none | 260 / 1181937 / 104109 / 36115 | 0 / 0 / 0 / 0 | 260 / 1181937 / 104109 / 36115 | 66121 | 27.8, 29.7, 24.8, 26.2, 28.3, 32.3, 25.6, 27.4, 26.7, 23.2 | 20 of 20 | 27.8, 29.7, 24.8, 26.2, 28.3, 32.3, 25.6, 27.4, 26.7, 23.2 | 0, in 0 of 10 (0.000 to 0.278) | 0, in 0 of 10 (0.000 to 0.278) | 0, in 0 of 10 (0.000 to 0.278) | 0, in 0 of 10 (0.000 to 0.278) | 0, in 0 of 10 (0.000 to 0.278) | not applicable | not applicable | not applicable | not applicable | not applicable | not applicable |

No result here is a LangSpan advantage unless the counts above show it.

## Versions and seeds

- Agent CLI: 2.1.332 (Claude Code)
- Requested model: unknown
- Models: claude-opus-5-5
- LangSpan commit: 1b10da8ea68179cef6184cb8bc5c6b40d8a121a6
- LangSpan binary SHA-256: 0f31f69acb308428ce71cbdf3a8e366db92206a841224f802553846386c2f3ca, unknown
- Git: git version 2.56.0
- Python: 3.15.2
- Seeds: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10
