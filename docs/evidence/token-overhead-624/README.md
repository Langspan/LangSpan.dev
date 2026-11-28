# Token overhead of the LangSpan arm, before and after the cut (#624)

Live push-contention benchmark (#611 setup): real Claude Code sessions in the
clean benchmark configuration, `push_contention`, N = 5, seeds 1 to 3, langspan
arm with one-step landing. Three trials per side, so the numbers are
directional only.

| | Before (the #611 run, 28 Nov) | After (28 Nov) |
|---|---|---|
| Agent CLI, model | Claude Code 2.1.332, claude-opus-5-5 | Claude Code 2.1.332, claude-opus-5-5 |
| LangSpan commit | 38cbd17b | c443aaab (clean release build of that commit) |
| Combined build passed | 3 of 3 | 3 of 3 |
| Tasks accepted | 15 of 15 | 15 of 15 |
| Stale-name writes admitted | not applicable to this family | not applicable to this family |
| Semantic or merge conflicts | 0 | 0 |
| Push rejections | 1 | 0 |
| Turns, per seed | 63, 70, 57 | 41, 47, 48 |
| Tokens per trial, run total: input / cache read / cache write / output | 296 / 2,746,525 / 249,446 / 37,120 | 224 / 1,424,585 / 99,323 / 29,447 |
| Cache-read tokens, per seed | 873k, 1,024k, 850k | 408k, 496k, 521k |
| Tokens per session, all four counts, mean of 15 sessions | 202k | 104k (about 49% lower) |
| Cache-read tokens per session | 183k | 95k |
| All landed after (s), per seed | 43.7, 60.9, 40.4 | 32.5, 32.6, 29.0 |

`push_contention` uses independent changes, so it does not measure stale
writes; this run shows no loss in green builds, accepted tasks or landing.
The before side is the retained #611 run from the same day and the same
Claude Code version; it was not repeated. The shared and worktrees arms were
not re-run, so the comparison with them is still #611's. The run records stay
local with their transcripts (`lsd/bench/contention-exp-20261128-0240` and
`lsd/bench/contention-after-624-20261128-1720`).
