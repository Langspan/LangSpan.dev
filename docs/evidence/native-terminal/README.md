# Terminal onboarding review

Use a disposable checkout with one agent installed. Give each participant the
same tasks and a fresh home. Start the first exercise at the shell with
`langspan setup --interactive`. Start the final exercise in `langspan live`
with two sessions and a refusal on the same file.

| Task | Record as complete when the participant can… |
| --- | --- |
| Choose an agent | Select their intended agent and reach the preview. |
| Inspect changes | Find the exact file list before approving setup. |
| Connect | Start a fresh agent in the checkout and identify the observed hook and MCP states. |
| Investigate | Find the refused file and identify the holder from the evidence. |

For each task, record completion without a hint, elapsed time, and time spent
waiting for the agent host. Record whether the participant can distinguish
saved settings from a received hook and a verified MCP briefing. Keep private
session details out of the results.

Bare `langspan` opens this flow by the owner's decision of 2 December 2026
([ADR 0040](../../adr/0040-one-command-setup.md#terminal-setup-and-live)); since
[ADR 0063](../../adr/0063-start-a-crew-from-langspan.md), only on a computer
where no agent is set up yet. The
uncoached trial with five developers unfamiliar with the flow still decides
whether it stays: at least four must complete each task, and all five must
distinguish the three connection states. The trial is pending.

## Prototype checks on macOS arm64

At 80×24, an isolated checkout and a fresh Claude Code process produced the
startup-hook receipt after the guide saved its settings. MCP remained pending.
A separate native briefing attempt hit the host's account usage limit. A saved
configuration and a received hook therefore count as two distinct observations.

The Live exercise used a separate local coordinator and two hook fixtures. The
coordinator admitted a write to `guide.md` and refused a second session's edit
of the same path. The terminal identified the holder. These inputs test the
product's admission and display path. They simulate the two editors.

In one optimized preview build, an idle Live process consumed less than 0.02
CPU seconds in eight elapsed seconds with an empty local coordinator. Help
appeared within 55 ms while the coordinator process was suspended. These
single-machine spot checks exclude daemon CPU and do not establish a latency
bound.

## Recordings of this branch

[onboarding.mp4](onboarding.mp4) and [live.mp4](live.mp4) record a debug build
of this branch on macOS arm64, 2 December 2026. Each is 17 seconds at 8 frames
per second. They are screen recordings of the real binary, not mock-ups:

- **Onboarding.** Bare `langspan` in a fresh home with Claude Code and Codex
  folders and a new Git checkout, at 100 × 46. The run unchecks and rechecks
  Codex, reviews the plan, applies it and waits at the connection step. Midway,
  the recording sends one Claude Code `SessionStart` hook through the installed
  hook command, and the checklist ticks **Observed**. No MCP briefing was sent,
  so **Verified** stays **Waiting**. A stand-in `launchctl` on `PATH` started
  the coordinator for the temporary home, so nothing was registered with
  launchd.
- **Live.** `langspan live` at 120 × 34 against a coordinator fed real hook
  events for three Claude Code sessions: one holds `a.txt`, a second is refused
  on it, and a third holds `b.txt`. The run moves through the overview,
  details, each section, a filter and the key list.

[value.mp4](value.mp4) records Live's Value section (27 seconds, 8 frames per
second, 120 × 34), a debug build on macOS arm64, 3 December 2026. It ran in a
local clone of this repository with `origin/HEAD` at `main` and GitHub data
on, read through the owner's own `gh` sign-in, so the releases, DORA keys,
work mix and backlog are this repository's own on that day. The coordinator
was new, fed the three Claude Code sessions of the Live recording, so
Coordination shows one refused write. The run moves between sections with
`]`, opens the tables and charts by window with `t`, goes back with `[` and
opens the key list. One earlier attempt had GitHub answer late: the two
GitHub keys then said "Not read: gh did not answer within 20 seconds" and the
other sections still showed. No log line reached the screen in either run;
they went to `live.log`.

[live-redesign.mp4](live-redesign.mp4) records the redesigned Live (42
seconds, 8 frames per second, 120 × 34), a debug build on macOS arm64, 3
December 2026. Live opened first on a new coordinator; then three Claude
Code sessions worked in one checkout through the real hook command, driven
by a script: one held `src/retry.rs`, the second was refused on it, read it
again after the first saved, and saved; the third edited `src/queue.rs`. The
refusal arrives as a notice and marks Refusals unread. The run opens Lanes,
inspects the second session's steps (Write held, Read again, Saved after
re-reading), copies a path, switches section and opens a row with two
mouse clicks, finds the Queue through the palette, pauses and resumes, and
opens the key list. The copy went to a terminal emulator, which does not
show the clipboard.

The terminal was a pseudo-terminal replayed through the `pyte` emulator and
rendered with Menlo. Dim text renders at full brightness in this renderer; real
terminals dim it. Its line spacing also leaves a gap between the rows of a
chart's columns, which a terminal draws touching.
