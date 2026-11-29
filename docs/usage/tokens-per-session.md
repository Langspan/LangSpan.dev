# Tokens per session

`usage` shows how many tokens each Claude Code session spent, per model, on
this machine. The hooks record a turn's counts at its stop, but only when you
turn it on, because it means reading the session's transcript, which holds
your prompts and the model's replies.

To turn it on, run `langspan install --hosts claude-code --usage on --apply`.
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

`--usage on` works with `install`, `setup` and `hooks install claude-code`;
installing again without it turns it off. Off, the hooks open no transcript.

## What is recorded

At each `Stop`, `StopFailure` and `SubagentStop`, the hook reads the lines
Claude Code added to the session's transcript since that session's last stop,
at most 4 MiB at a time, and keeps only the usage of each assistant message:
input, output, cache write and cache read tokens, counted once per message,
and the last model named. A subagent's turns are read from its own transcript
and recorded as its own session. Prompts, replies and tool output are passed
over line by line and never stored or logged. The counts go to the
coordinator as one `usage_recorded` event per turn; nothing reaches an
agent, and the stop's answer is the same
with usage on or off.

A transcript that is missing, unreadable, not a regular `.jsonl` file or not
yet complete records nothing for that turn; the hook's log line says why, and
a line still being written is read at the next stop. Only Claude Code's
transcripts are read.

## Reading it

`langspan usage [WORKSPACE] [--since RFC3339] [--json]` sums the recorded
turns per session and model, in one workspace or in all of them, from the
`--since` time when given. It reads the newest 100,000 recorded turns and says
when older ones may be missing. `--json` prints the protocol answer: `rows`
(`session_id`, `host`, `model`, `tokens` with `input`, `output`,
`cache_write` and `cache_read`, and `turns`; at most 200, the rest counted in
`omitted_rows`), the sum in `tokens` and `turns`, `undated_turns` (turns
recorded by a run without a clock anchor, left out when `--since` is given)
and `older_unread`.

## Cost

LangSpan shows tokens only; it stores and fetches no prices. If you keep a
price file at `prices.json` in the state directory (owner-only, `0600`), the
table gains a column headed with its currency and "from prices.json", computed
from that file alone:

```json
{"currency": "USD",
 "per_million_tokens": {"claude-opus-5-5":
   {"input": 5, "output": 25, "cache_write": 6.25, "cache_read": 0.5}}}
```

A model the file does not price shows `-`. A malformed file is an error that
names it. `--json` stays tokens only. For a subscription, the figure is only
what the same tokens would cost at the prices in your file, not what you pay.
