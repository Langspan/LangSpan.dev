---
name: usability-research
description: Find and fix what makes a LangSpan task hard to discover, understand or finish. Use when asked to make onboarding or setup effortless, reduce steps, fix confusing labels or messages, help people find what needs attention, or check whether users can complete a task without help.
---

# Usability research

Watch a person or a fresh agent try the task without hints, and fix what
misled them. More help text is not a fix.

## Load

From the [catalog](../../../docs/engineering/catalog.md): UX-001 to UX-008,
DES-001, DES-013, DES-016 to DES-019, TUI-001 to TUI-004 and ORG-010 Feature
map. The onboarding
[stretch target](../../../docs/engineering.md#stretch-targets) defines its
measurement. Load `terminal-design` for the fix.

## Protect first

- Progressive disclosure never hides a risk, such as a write to the user's
  settings.
- Keep "saved", "observed" and "verified" distinct in what the screen says.

## Method

1. **Pick representative tasks,** such as "connect an agent and see
   coordination happen", with a clear end state.
2. **Measure the baseline:** completion, errors, hints needed and time. Time
   the external host's own latency separately.
3. **Observe uncoached.** Give a fresh person, or an agent with no extra
   context, the goal only. Record the first choice and where it went wrong.
4. **Diagnose** with the principles: weak information scent, too much at
   once, a missing undo, no recovery from an error.
5. **Fix the cause:** a label, the order of steps, a default, a recovery path.
6. **Test the edges:** empty, singular, extreme, interrupted and failure
   states, and a narrow terminal.
7. **Repeat the observation** and compare with the baseline.

## Tools

- A fresh terminal and a scratch home (`HOME=$(mktemp -d)`) for an uncoached
  first run.
- `tmux` or VHS to record what the tester saw.
- A fresh agent session given only the goal, as a stand-in tester.

## Examples

- Good: three of four testers looked for "Settings" to see what setup wrote.
  The summary now leads with "Wrote 3 files" and a key to show them, and
  everyone found them.
- Bad: adding a paragraph of instructions above a confusing menu.

## Evidence and acceptance

- Baseline and after measurements on the same tasks, with the number of
  people or runs.
- Recorded first choices and failures.

## Continue, stop or escalate

- Continue while a task has a common failure point.
- Escalate changes to what setup writes or to the product's terms.

## Failure modes

- Coaching the tester.
- Measuring only the author's own run.
- Counting a saved setting as verified coordination.
