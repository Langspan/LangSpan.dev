# Token counts recorded at each stop: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), model `claude-opus-5-5`, a debug build of `trunk`,
hooks installed with `langspan hooks install claude-code --usage on
--prompt-summary off --apply` in a temporary Git repository with its own
coordinator. Sign-in was the agents' own folder (`CLAUDE_CONFIG_DIR`). Part
of #92.

Run: `LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_usage
--run-ignored only` ([test](../../../tests/live/claude_usage.rs)).

## Observed

Each run is one session of two turns: the first asks for a one-word reply and
carries a marker tag in its prompt, the second resumes the session
(`--resume`) with another one-word prompt. Neither needs a tool, so nothing
asked for permission.

| Run | Turn | `usage_recorded` (input, output, cache write, cache read) | Claude Code's `result.usage` for the turn |
| --- | --- | --- | --- |
| 1 | 1 | 2, 4, 17,504, 11,837 | 2, 4, 17,504, 11,837 |
| 1 | 2 | 4, 3, 14,955, 14,400 | 4, 3, 14,955, 14,400 |
| 2 | 1 | 2, 10, 17,519, 11,837 | 2, 10, 17,519, 11,837 |
| 2 | 2 | 4, 3, 14,965, 14,411 | 4, 3, 14,965, 14,411 |
| 3 | 1 | 2, 10, 11,519, 11,837 | 2, 10, 11,519, 11,837 |
| 3 | 2 | 4, 3, 8,965, 14,411 | 4, 3, 8,965, 14,411 |
| 4 | 1 | 2, 10, 17,513, 11,837 | 2, 10, 17,513, 11,837 |
| 4 | 2 | 2, 3, 17,315, 14,413 | 2, 3, 17,315, 14,413 |

- After the first turn the coordinator held one `usage_recorded` event; after
  the resumed turn, two. The first was unchanged, so the second stop read only
  what its turn added.
- The two events add up to the whole transcript's sum, read again from its
  start after the run (run 2: 6 input, 13 output, 32,484 cache write and
  26,248 cache read tokens; two messages, 265,643 bytes).
- Each event named the session (`claude-code.<session>`) and the model.
- The prompt's marker and a marker the model was asked to reply with were both
  in the transcript and in no file of the state directory (the SQLite log and
  its write-ahead log, the offsets).

Run 1 failed on its last check: the prompt's marker was in the log's
write-ahead file because the install kept the default prompt summary, which
records the prompt's first line as the session's task, by design and apart
from usage. The test now installs with `--prompt-summary off` and also plants
a marker in the reply; runs 2 to 4 passed. Run 4 is of the final code, after
the record commands moved into the core's `records` module and `turn_ms` was
left out.

## Not shown

- **Cost.** No price file was present; the run shows tokens only.
- **SubagentStop and StopFailure.** `tests/usage_hook.rs` covers a subagent's
  own transcript with a real coordinator and the hook executable; no host run
  started a subagent or ended on an error.
- **A long session.** Each turn here was far under the 4 MiB read bound.
- **A change in approach.** Nothing reaches the agent; this shows that the
  counts were recorded, not that anyone used them.
- **Sample size.** One host, one model, four sessions of two turns each.

## The recap against the host's own figures (issue #62)

The same test now also runs `langspan recap live --json` after the two turns
and compares the session's `usage` with the sum of the two `result.usage`
objects Claude Code printed. One run on 29 November 2026 (same host and model
as above, a debug build of `trunk`): `usage` was `turns` 2, `model`
`claude-opus-5-5`, input 6, output 13, cache write 32,613, cache read 26,249,
equal to the host's sums on all four counts; the test passed. Part of #62.

Not shown: a billing kind or a cost in the recap (not built), a host other
than Claude Code, and more than one run of this check.
