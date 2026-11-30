# Tokens per session

**For:** developers who want to see how many tokens each Claude Code session
spent, per model, on this machine.
**Covers:** turning usage recording on, what the hooks record, `langspan
usage` and its `--json` fields, and an optional price file.
**Before you start:** LangSpan's hooks installed for Claude Code
([set up in one command](set-up-in-one-command.md)).

## Turn recording on

The hooks record a turn's counts at its stop, but only when you turn it on.
Recording means reading the session's transcript, which holds your prompts
and the model's replies.

```sh
langspan install --hosts claude-code --usage on --apply
```

`--usage on` works with `install`, `setup` and `hooks install claude-code`.
Installing again without it turns it off. Off, the hooks open no transcript.

In this run of langspan 0.16.0, the `Stop` hook read one real Claude Code
transcript, recorded its 42 messages as one turn of session `carol`, and
`usage` printed:

```text
$ langspan usage demo
session            host         model            input  output  cache_w  cache_r
claude-code.caro…  claude-code  claude-opus-5-5  82     16.8k   110k     3.6M
1 turn(s): 82 input, 16.8k output, 110k cache write and 3.6M cache read tokens in all.
```

Before any turn is recorded, it prints `No token counts recorded. Install the
hooks with --usage on to record each turn's at its stop.`

## What is recorded

```mermaid
flowchart LR
    Stop["Stop, StopFailure<br/>or SubagentStop hook"] -->|"reads new lines, 4 MiB at most"| Tx["Session transcript"]
    Tx -->|"usage of each assistant message"| Hook["Hook"]
    Hook -->|"one usage_recorded event per turn"| Coord["Coordinator"]
    Coord -->|"langspan usage"| Table["Table per session and model"]
```

*Figure 1. At each stop, the hook reads only the transcript lines added since
the session's last stop, keeps the usage counts, and sends the coordinator one
event per turn.*

At each `Stop`, `StopFailure` and `SubagentStop`, the hook reads the lines
Claude Code added to the session's transcript since that session's last stop,
at most 4 MiB at a time.

| Kept | Never stored or logged |
| --- | --- |
| Input, output, cache write and cache read tokens, counted once per message | Prompts |
| The last model named | Replies |
| | Tool output |

A subagent's turns are read from its own transcript and recorded as its own
session. Prompts, replies and tool output are passed over line by line. The
counts go to the coordinator as one `usage_recorded` event per turn. Nothing
reaches an agent, and the stop's answer is the same with usage on or off.

Only Claude Code's transcripts are read.

| Case | Result |
| --- | --- |
| A transcript that is missing, unreadable, not a regular `.jsonl` file or not yet complete | Nothing is recorded for that turn; the hook's log line says why. |
| A line still being written | Read at the next stop. |

## Read the counts

```sh
langspan usage [WORKSPACE] [--since RFC3339] [--json]
```

`usage` sums the recorded turns per session and model, in one workspace or in
all of them, from the `--since` time when given. It reads the newest 100,000
recorded turns and says when older ones may be missing.

`--json` prints the protocol answer:

| Field | Meaning |
| --- | --- |
| `rows` | At most 200, each with `session_id`, `host`, `model`, `tokens` (`input`, `output`, `cache_write`, `cache_read`) and `turns`. |
| `omitted_rows` | How many rows past 200 were left out. |
| `tokens`, `turns` | The sum. |
| `undated_turns` | Turns recorded by a run without a clock anchor; left out when `--since` is given. |
| `older_unread` | Whether older turns may be missing. |

## Cost

LangSpan shows tokens only; it stores and fetches no prices. If you keep a
price file at `prices.json` in the state directory (owner-only, `0600`), the
table gains a column headed with its currency and "from prices.json",
computed from that file alone:

```json
{"currency": "USD",
 "per_million_tokens": {"claude-opus-5-5":
   {"input": 5, "output": 25, "cache_write": 6.25, "cache_read": 0.5}}}
```

| Case | Result |
| --- | --- |
| A model the file does not price | Shows `-`. |
| A malformed file | An error that names it. |
| `--json` | Stays tokens only. |
| A subscription | The figure is only what the same tokens would cost at the prices in your file, not what you pay. |

## Check that it worked

After one Claude Code turn with `--usage on`, run `langspan usage`. It prints
one row for that session and model, and the turn count.

## Next steps

- [Tokens per merged change](tokens-per-merged-change.md)
- [Configuration and limits](configuration-and-limits.md)
