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

The default entry point is gated on an uncoached trial with five developers
unfamiliar with the new flow. At least four must complete each task, and all
five must distinguish the three connection states. The trial is pending.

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
