---
name: terminal-design
description: Design, polish or review LangSpan's terminal interface, setup guide and CLI output so they are clear, instant and honest. Use when asked to make the TUI feel exceptional or premium, improve Live, the run view, the home screen, setup or onboarding screens, add motion or a mascot, fix focus or keyboard behavior, or review a terminal screen.
---

# Terminal design

The terminal interface is a professional instrument. Keys act instantly,
what needs attention comes first, and every effect reports a real change of
state.

## Load

From the [catalog](../../../docs/engineering/catalog.md): TUI-001 to TUI-006,
ORG-009 Runtime verification, ORG-013 User-facing state charts, VER-005
Property-based testing, UX-001 to UX-008, DES-001 to DES-009, DES-011 to DES-014 and DES-016 to
DES-020, and the
[interaction design](../../../docs/engineering-standard.md#interaction-design)
frequency model and test matrix. Load `performance-engineering` for
responsiveness and CPU, and `usability-research` for a task people get lost
in.

## Protect first

- Keep the shared data and operation model: the interface reads what the CLI
  and MCP read and never computes its own truth.
- Never block input for an effect. `LANGSPAN_NO_ANIMATION` keeps everything
  still.
- Never invent progress, and keep "now" apart from "recent".

## Method

1. **Look at the real thing first.** Run the binary in a real terminal, or
   drive it with `tmux send-keys` and `tmux capture-pane`, and record the
   current state before proposing anything.
2. **Name the user's goal** and the most consequential moment on the screen,
   such as a blocked edit or a failing gate.
3. **Order by attention:** what needs action, then what is running, then
   history. Each item says what happened, why, and what to do next.
4. **Check the keys:** every action works from the keyboard, Escape closes at
   once, focus is predictable, selection survives refresh, and the shell is
   restored on exit and on error.
5. **Give motion a job.** Name the state change each effect reports. Keys and
   navigation never animate. A rare moment, such as finishing setup, may.
   Draw each frame from the state and elapsed time alone, as Ember's `pose`
   does, so a test can render any frame and the still one.
6. **Break it with worst-case data** from the matrix: zero, one and 100
   agents, a 90-character name, wide characters, a narrow terminal, a resize
   during refresh, monochrome and a disconnected coordinator. Change the
   data, not the component.
7. **Compare alternatives** when the choice is a matter of judgment, and let
   the owner decide.
8. **Review the rendered result** with someone who didn't build it, doing the
   task without coaching, Escape included.

## Tools

- `tmux new-session -d`, `tmux send-keys` and `tmux capture-pane -p` to drive
  and capture the real binary at a chosen size.
- `LANGSPAN_NO_ANIMATION=1` for the still version.
- `src/cli/live/tests.rs` and `tests/live_terminal.rs` for automated checks.
- `ps -o %cpu` on the running process for idle CPU.
- The [feature map](../../../docs/feature-map.md): each feature's shared name,
  where a user meets it, and the command or browser check that shows it
  working.

For a live comparison, use the [worked interaction review](../web-design-engineering/references/comparing-interactions.md).

## Examples

- Good: a held edit shows "held: src/auth.rs, read by claude-2 3 s ago,
  re-read and retry", above the activity list, in bold, not only in color.
- Bad: a shimmer on every row, or a 200 ms slide when Escape closes the
  inspector.
- Bad: a header that counts "0 active" beside sessions from an hour ago.

## Evidence and acceptance

- Before and after captures from a real terminal, with the terminal size.
- Before capturing a recording, wait for specific text on the screen, not
  for a fixed time.
- Watch a recording before attaching it. One that stops before the intended
  frame proves nothing.
- Keyboard-only completion of the task, Escape included, with motion on and
  off.
- The worst-case matrix exercised, in `src/cli/live/tests.rs` where it can be
  automated.
- Idle CPU, measured.

## Continue, stop or escalate

- Continue through the matrix until each case renders legibly.
- Escalate a change of the product's look, name or mascot to the owner with
  alternatives.

## Failure modes

- Decorating instead of informing.
- Color as the only signal.
- Testing only with perfect demo data.
- Copying another product's look.
