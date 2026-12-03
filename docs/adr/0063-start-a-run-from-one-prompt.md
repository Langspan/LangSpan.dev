# ADR 0063: Start a run of agents from one prompt

**Status:** Proposed, 3 December 2026, from the owner's design review of
LangSpan Live. Builds on [ADR 0047](0047-coordinating-planned-work.md)
(checking a split of planned work), [ADR 0059](0059-dispatch-agents-from-an-issue-queue.md)
(starting headless agents through fixed host command lines),
[ADR 0054](0054-landing-gate-declared-in-the-repository.md) (landing) and
[ADR 0040](0040-one-command-setup.md#terminal-setup-and-live) (Live).

## Context

Today a developer starts each agent by hand: open a terminal, start Claude
Code, paste the task, repeat for Codex, then open `langspan live` to watch
them. LangSpan already holds most of what it would take to do this for
them: `plan_work` splits planned work into groups that don't touch the same
files, `dispatch` starts headless Claude Code, Codex and Cursor sessions
through fixed command lines with recorded logs, and `land` and `promote`
take a change to the integration branch and through the repository's own
pipeline.

The owner described the journey wanted: sit down, type `langspan`, write
what needs doing, pick the harness, and let LangSpan plan it, start the
sessions with its skills, coordinate them and take the work as far as
chosen, watched from Live. Agents a developer starts by hand must keep
working exactly as they do now.

## Decision

**Live offers a run: one prompt, planned by an agent in the chosen
harness, checked by LangSpan, approved by the owner, worked by headless
agents and taken as far as the owner chose. It is an option; LangSpan's
core stays coordinating the agents people start themselves.**

1. **One prompt.** Live's home screen asks "What are we working on?". The
   owner types the work, or takes the next issue of the backlog, and picks
   the harness that plans it (a detected host with LangSpan's hooks).
2. **One planner agent drafts the split.** LangSpan has no model of its
   own. One headless session in the chosen harness reads the repository
   and returns the pieces: a title, a prompt and the files each will touch,
   as JSON that LangSpan validates.
3. **LangSpan checks the split.** The pieces go through `plan_work`: pieces
   that would edit the same lines, or that a symbol links, are joined, and
   the files other sessions hold now are named. The owner sees the result.
4. **The owner approves before anything starts.** The plan review shows
   the pieces, the agents that will start, the harness of each, when the run
   is done and its limits. Nothing starts without this step.
5. **Agents run headless.** Each group gets one headless session through
   `dispatch`'s host command lines, in this checkout by default (LangSpan
   holds overlapping edits) or a worktree of its own. Live shows each
   session's lane and its output; the owner talks to a session with
   `langspan message --now`. Stepping into a session's own terminal is
   deferred.
6. **When a run is done is chosen per run, and remembered.** Four levels:
   when its checks pass; landed on the integration branch; through to
   production by the repository's own CI/CD, which LangSpan watches and
   never replaces; and on through the backlog, taking the next ranked issue
   under the same limits.
7. **Every run has limits, set on the plan review:** the most agents at
   once, a time and a spend bound, stop everything when the integration
   branch goes red, the backlog's scope (a label or milestone) and the
   sessions' permissions (edits allowed; commands limited to the project's
   checks by default). A limit reached pauses the run and says why.
8. **Live may act.** Starting, pausing and stopping a run, and every
   message or action that reaches a session, ask first and are recorded
   as the owner's. Text from agents and repositories stays data, never a
   trigger.
9. **Weft**, the mascot, appears only at moments of the journey: napping
   on the home screen, weaving on plan review, holding a sign when a run
   stops for the owner, a hop when a piece ships. `LANGSPAN_NO_ANIMATION`
   keeps every pose still.

### In slices

1. This ADR; `langspan run plan --host HOST PROMPT`: the planner session
   and the checked split, as JSON, usable without Live.
2. `langspan run start --plan FILE --done checks`: one session per group
   through `dispatch`'s launcher, recorded and visible in Live.
3. Live: the prompt, the plan review and the run view.
4. The other levels of done (land, production, backlog) and the limits.
5. Weft.

## Consequences

- LangSpan can now start agents for the owner. This is a new trust
  boundary: Live stops being read-only, and the threat model gains a row
  for runs (who may start one, what a planner's JSON may contain, the
  sessions' permissions, the limits that stop them).
- A planner's split is only as good as the planner. The plan review and
  `plan_work`'s check are the guards, and the review is never skipped.
- Headless sessions can't ask the owner before a command. The permissions
  chosen on plan review are therefore narrow by default, and widening them
  is an explicit choice.
- Positioning holds: LangSpan coordinates the agents people run; a run is
  an optional way to start them. [Positioning](../positioning.md) says so.
- Token spend moves into LangSpan's view; the spend limit and Value's
  figures report it, and nothing claims a saving.

## Revisit when

- Owners skip the plan review in practice, or ask to: then the review's
  value and the default levels need measuring.
- Stepping into a session's terminal is asked for often enough to justify
  hosting sessions in panes.
- A run's results can be compared with hand-started sessions on the
  mission's measures (repair, relay, review effort).
