# Wake with Claude Code as a real host

**Recorded:** 29 November 2026, macOS 27.2 arm64. Part of
[issue #22](https://github.com/Langspan/LangSpan.dev/issues/22)
([ADR 0049](../../adr/0049-wake-an-agent-for-an-untaken-message.md)).

| Component | Version |
| --- | --- |
| LangSpan | debug build of the shared checkout with the wake worker (`cargo nextest`, Rust 1.100.0) |
| Claude Code | `claude --version`: `2.1.332 (Claude Code)`, unmodified |

Claude Code ran signed in through the agents' own folder,
`CLAUDE_CONFIG_DIR=~/.local/state/langspan-hosts/claude`, never the owner's.
That folder's settings allow no tool beyond what Claude Code allows
unattended by default, and nothing approved a prompt: the coordinator started
it with exactly `-p PROMPT`, no permission, trust or bypass flag.

The run is `tests/live/claude_wake.rs`:

```text
CLAUDE_CONFIG_DIR=~/.local/state/langspan-hosts/claude LANGSPAN_LIVE_CLAUDE=1 \
  cargo nextest run --test claude_wake --run-ignored only --no-capture
```

It made a throwaway repository whose `README.md` starts with the word
`marigold`, installed LangSpan's Claude Code hook in the main checkout's
local settings (which Claude Code also runs for a session in a linked
worktree), started a coordinator with `LANGSPAN_TEST_WAKE_SECOND_MS=100` (so
`--after-s 60` waits 6 s), turned wake on and sent one owner message:

> Read README.md and reply with only the word on its first line.

Files:

- [events.jsonl](events.jsonl): every wake and message event of the run, in
  order, as the test printed them (the home directory written `~`).

## Results

| Measure | Observed |
| --- | --- |
| Wake started for the untaken owner message | `wake_started` 6.1 s after `message_sent` (the 6 s wait, then the next look) |
| The woken session named its wake | `wake_bound`, from Claude Code's own `SessionStart` hook in the wake's worktree |
| It took the message in its start briefing | `message_acknowledged`, `via: briefing`, by that session |
| It acted on the message without any approval | It read `README.md` (Claude Code's read tool needs no approval) and replied `marigold` |
| Its answer came back | `wake_answered` with `marigold`; then `wake_finished`, `exited`, exit 0, 6.4 s |
| The next session was briefed | A new `SessionStart` in the main checkout was given the wake's handoff: "Woken for message m-1: it finished after 0 min; its work is on branch langspan/wake/wake-1-2338409217. Its answer: "marigold"" |
| Its own worktree | `STATE/wake-worktrees/wake-1-2338409217` on branch `langspan/wake/wake-1-2338409217`; the main checkout stayed on `main` |

Message to wake end: 12 s. One run (n = 1); this shows the path works with
the real host, not how often an agent finishes a real task this way.

## Not shown here

- Codex: not a wake host until a woken `codex exec` start has a retained
  capture like this one (ADR 0049).
- A push or landing by a woken session: refused by the hook, shown with a
  stand-in host in `tests/wake.rs`, not with a model that tried one.
- A wake stopped at its run limit with a real host: shown with a stand-in
  host in `tests/wake.rs`.
