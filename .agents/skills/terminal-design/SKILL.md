---
name: terminal-design
description: Design, polish or review LangSpan's CLI output, setup and status line so they are clear, instant and honest. Use when asked to make the terminal output feel exceptional or premium, improve the bare command, the swarm view, setup or onboarding, or the status line, or review what a command prints.
---

# Terminal design

LangSpan has no screen of its own. Its commands and the hosts' status lines
are a professional instrument: they answer at once and what needs attention
comes first.

## Load

From the [catalog](../../../docs/engineering/catalog.md): TUI-001 to TUI-006,
UX-001 to UX-004, UX-006 to UX-008, DES-001 to DES-009, DES-011 to DES-014 and DES-016 to
DES-020, and the
[interaction design](../../../docs/engineering-standard.md#interaction-design)
frequency model and test matrix.

## Protect first

- Keep the shared data and operation model: the interface reads what the CLI
  and MCP read and never computes its own truth.
- Never add a screen or an effect a command must wait for.
- Never invent progress, and keep "now" apart from "recent".

## Method

1. **Look at the real thing first.** Run the binary in a real terminal, or
   drive it with `tmux send-keys` and `tmux capture-pane`, and record the
   current state before proposing anything.
2. **Name the user's goal** and the most consequential moment on the screen,
   such as a blocked edit or a failing gate.
3. **Order by attention:** what needs action, then what is running, then
   history. Each item says what happened, why, and what to do next.
4. **Check the questions:** each has a clear default and a flag that answers
   it, and without a terminal the command changes nothing.
5. **Check the pipe:** the same text reads well piped, with `NO_COLOR` and on
   a dumb terminal.
6. **Break it with worst-case data** from the matrix: zero, one and 100
   agents, a 90-character name, wide characters, control characters, a narrow
   terminal, monochrome and a disconnected coordinator. Change the
   data, not the component.
7. **Compare alternatives** when the choice is a matter of judgment, and let
   the owner decide.
8. **Review the rendered result** with someone who didn't build it, doing the
   task without coaching.

## Tools

- `tmux new-session -d`, `tmux send-keys` and `tmux capture-pane -p` to drive
  and capture the real binary at a chosen size.
- `src/cli/swarm_view/tests.rs`, `tests/setup/guide.rs` and
  `tests/coordinator/redteam_cli.rs` for automated checks.
- The [feature map](../../../docs/feature-map.md).

## Examples

- Bad: a second screen for what one status line already says.
- Bad: a header that counts "0 active" beside sessions from an hour ago.

## Evidence and acceptance

- Before and after captures from a real terminal, with the terminal size.
- Before capturing a recording, wait for specific text on the screen, not
  for a fixed time.
- Watch a recording before attaching it. One that stops before the intended
  frame proves nothing.
- The worst-case matrix exercised, in `src/cli/swarm_view/tests.rs` where it
  can be automated.

## Continue, stop or escalate

- Continue through the matrix until each case renders legibly.
- Escalate a change of the product's look, name or mascot to the owner with
  alternatives.

## Failure modes

- Decorating instead of informing.
- Color as the only signal.
- Copying another product's look.
