# Outline first for whole reads: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 (arm64), LangSpan debug build of the
`trunk` branch, Claude Code 2.1.332 run headless (`claude -p`). The hooks were
installed with `langspan hooks install claude-code --outline-reads on --apply`
in a temporary Git repository with its own coordinator. Paths are rewritten to
`/work/a11`; nothing else is edited.

The repository held one file, `src_big.rs`: 120 functions of 23 lines each,
2,760 lines and 86,865 bytes.

## Observed (one run)

The prompt told the session to read the file with `Read` and no offset or
limit, follow what the tool returned, and report the last line of
`handler_57`'s body. The steps are in [host-run.json](host-run.json); the
coordinator's event log is in [langspan-events.json](langspan-events.json).

1. The whole-file `Read` was refused by the `PreToolUse` hook. The reason
   Claude Code gave the model was the outline: "src_big.rs has 2,760 lines",
   then each function's name and lines.
2. The model's next call was `Read` with `offset` 1312 and `limit` 23, exactly
   the lines the outline gives for `handler_57` (57 × 23 + 1 to 58 × 23).
3. It answered correctly from those lines.
4. The log holds one `read_outlined` event (seq 32) for the session, the path
   and the file's digest. No second outline was given.

So a real host did read a large file whole, received the outline and then asked
for a line range.

## Context saved: measured once

| What the model received | Characters |
| --- | --- |
| The file read whole (the file's size) | 86,865 |
| The outline (the refusal text) | 2,406 |
| The line range it then read | 833 |
| Outline plus range | 3,239 (3.7% of the file) |

The outline is capped at 2,400 bytes, so its size does not grow with the file.
The figure counts characters in tool results. It is not a token count, and no
provider-billed token number was compared between runs.

## Not established

- **A control.** An earlier session, given a prompt that did not ask for a
  whole read, went straight to a range read by itself, so the outline was never
  needed. Whether an agent that would otherwise read the whole file reads less
  because of the outline rests on this one session, whose prompt asked for the
  whole read.
- **Sample size.** One session, one file, one host. Cursor is untested. Codex
  reads through shell commands and is not covered by the feature.
- **Task outcome.** The answer was correct, and the run did not compare it with
  one made without the outline, so it shows no effect on quality or total cost.
- **Cost of the refused read.** The refused call and the retry add a model turn.
  This run did not measure that against reading the file whole.
