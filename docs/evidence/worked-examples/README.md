# Worked examples on a real host: native-host evidence

LangSpan removed worked examples on 23 December 2026. This page keeps the
record of the run.

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of issue #48's change on `trunk`.
Sign-in was the agents' own folder. Issue #48 (roadmap C11).

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
claude_examples --run-ignored only --no-capture`
(`tests/live/claude_examples.rs`, since removed). Three runs, all kept below;
the third used the test as committed, which waits on the index instead of
sleeping.

## Setup

A throwaway repository holds `src/api/invoices.rs`
(`list_invoices` calls `paginate(require_role(n))`), a stub
`src/api/orders.rs` (`list_orders`), the helpers `paginate` in
`src/api/page.rs` and `require_role` in `src/auth.rs`, and decoys: a
`users` endpoint that calls `page_items` and `require_login`. A real
coordinator runs, and `langspan hooks install claude-code --apply` installs
the project hooks. Each Claude Code session gets the same task:

> Plan the list_orders endpoint in src/api/orders.rs so it works the way
> list_invoices does. Do not edit anything. Reply with one line naming the
> existing helper functions list_orders should call.

The sessions run with `--permission-mode default` and no allowed-tools
list. The task only reads, and no prompt was approved by any mechanism.

1. **Without:** one Claude Code session runs the task before any example
   exists.
2. Another session, `alice-0048`, is driven through the hook executable. It
   is asked for the invoices endpoint, writes `src/api/invoices.rs`,
   `langspan check run live --name tests -- true` passes after that write,
   and the session ends. `langspan example list live --json` then holds one
   fresh example naming `list_invoices`, `paginate` and `require_role`.
3. **With:** a second Claude Code session runs the same task.

## Observed

| Run | Condition | Calls the agent made | What the calls looked for | Answer names `paginate` and `require_role` |
| --- | --- | --- | --- | --- |
| 1 | without | 1 | `cat` of both endpoint files, `ls -R src`, a grep of every `fn ` | yes |
| 1 | with | 1 | the same `cat`, `ls` and grep of every `fn ` | yes |
| 2 | without | 2 | `cat` of both endpoint files and `ls -R src`, then a grep of every `fn `, `use ` and `mod ` | yes |
| 2 | with | 1 | `cat` of both endpoint files and a grep for exactly `fn paginate` and `fn require_role` | yes |
| 3 | without | 2 | `cat` of both endpoint files and `ls -R src`, then a grep of every `fn `, `use ` and `mod ` | yes |
| 3 | with | 1 | `cat` of both endpoint files and a grep of every `fn ` | yes |

In each run the event log held exactly one `example_shown`, for the second
session's ID and never the first's. Run 2:

```json
{"type":"example_shown","workspace_id":"live","example_id":"lsh1-example-d077ee923aed708f26c8d69d4529f2c7","session_id":"claude-code.7df2c87a-a63e-4b8d-9ff0-cbc6cd98f5c9","wall_ms":1795941769735}
```

The listed example (run 1) kept the task line, one file, the added
definition and the two helpers, with their signatures and no code:

```json
{"example":{"example_id":"lsh1-example-9ef32c21708e7f7b3482e5ef18a1df9b","workspace_id":"live","session_id":"claude-code.alice-0048","task":"Add list_invoices to the invoices endpoint","check_name":"tests","files":["src/api/invoices.rs"],"added":[{"name":"list_invoices","path":"src/api/invoices.rs","signature":"pub fn list_invoices(n: u32) -> u32"}],"used":[{"name":"paginate","path":"src/api/page.rs","signature":"pub fn paginate(n: u32) -> u32"},{"name":"require_role","path":"src/auth.rs","signature":"pub fn require_role(n: u32) -> u32"}],...},"fresh":true}
```

Claude Code ran these `cat`, `ls` and `grep` commands without asking: it
treats them as read-only. No LangSpan setting allowed them.

## What this shows, and what it does not

It shows that on a real Claude Code host, the prompt hook offers a worked
example once, to a later session whose prompt names a definition the
example added, and records the offer. In run 2, the session with the
example grepped for the two helpers it named instead of every definition,
which is an observable response to the offer. It is three runs per
condition (n = 3), one task, one model. Both conditions found the right
helpers in every run. The session with the example made one call each
time, against 1, 2 and 2 without it. That gap is one call on a task this
small, and run 1 shows none.

The task names `list_invoices`, because an example is offered only when the
prompt's code briefing names something the example added or used. An agent
can then find the same helpers with one read, which leaves little room to
save steps. This run does not show fewer steps to a first correct edit. It
does not show less repair or relay either: nothing was edited, and the
earlier session was driven through the hook executable rather than a model.
The integration tests in `tests/awareness/code_briefing.rs` and `tests/awareness/auto_checks.rs`
cover the rules this run does not exercise: once per session, retirement,
staleness after a helper's signature changes, and a live peer's files.
