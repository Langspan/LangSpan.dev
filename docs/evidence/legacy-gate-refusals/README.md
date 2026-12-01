# Legacy landing gate: test refusals, 28 and 29 November 2026

This is the public record behind the count of **279** test refusals of the
legacy landing script. It measures a script, not a LangSpan command.

| | |
| --- | --- |
| Gate | `land.sh`, the orchestrator's script that rebuilt each commit set on the newest trunk and ran the architecture ratchets, the content and fixed-sleep checks, clippy, the TypeScript client tests and the fast lane of `check.sh` before it pushed. It was retired in favour of `langspan land` ([#877](https://github.com/Langspan/LangSpan.dev/issues/877)). |
| Dates | 28 November 2026 10:30 to 29 November 2026 23:23:17, UTC-6 (the days in `rows.tsv` are UTC-6 days) |
| Counting unit | One invocation of the script that ended with "failed on top of trunk" or "nothing was pushed". A retry of the same commit set is another invocation, so the figure is not a count of distinct changes or of defects. |
| Result | 28 Nov: **132**. 29 Nov: **147**. Total: **279** |

Every classified invocation in the window is a row in [rows.tsv](rows.tsv): its
UTC-6 day and the outcome class (`landed`, `refused_conflict`,
`refused_tests:<gate>`, and the unfinished or unreadable ones). From this directory,
count the two days and the full window with Git.

```sh
git grep -hc "^2026-11-28[[:space:]]refused_tests:" -- rows.tsv
git grep -hc "^2026-11-29[[:space:]]refused_tests:" -- rows.tsv
git grep -hc "[[:space:]]refused_tests:" -- rows.tsv
```

By gate, the 279 are: architecture ratchets 88, fast lane of `check.sh` 72,
TypeScript client 48, content check 28, fixed-sleep check 20, clippy 7, other 16.

## How the rows were made

The invocations come from the Bash calls in the agents' Claude Code
transcripts for the shared checkout. A call counts when its command runs
`land.sh` on a commit list. The outcome is read from the end of the call's
output, or of its background-task output. The rows keep no session
identifiers, commands or commit IDs, and the transcripts are not published:
they hold repository text and local paths. A reader can therefore check the
tally and the stated rules, not the classification of each row.

## Limits

- 114 of the 736 invocations are in the `unknown` class: killed or timed out,
  output cut off or missing, or a tool refusal. Some of them may have been test
  refusals, so 279 is a lower bound on test refusals among invocations.
- The figure describes the script and the checkout's workload on these two
  days. It says nothing about `langspan land`; measure that from native
  records under [#878](https://github.com/Langspan/LangSpan.dev/issues/878).
- It is not a rate of defects or a comparison with any other pipeline.
