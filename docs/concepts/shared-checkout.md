# The shared checkout

**For:** developers who run several agents against one repository.
**Covers:** why LangSpan defaults to one checkout, how each agent commits only
its own lines, and the rule for an agent's push.

In the default mode, all agents work in one checkout of the repository
([ADR 0046](../adr/0046-shared-checkout-by-default.md)). Each agent sees the
others' uncommitted edits immediately, and LangSpan refuses an edit that
overlaps one. To give each agent its own worktree instead, see
[when to use worktrees](../adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead).
LangSpan then briefs each agent about the others' work but doesn't hold an edit
in one worktree for another.

## Commit only your own lines

Sessions in one checkout share one Git index. `git add -A` or a plain
`git commit` would take another session's unfinished work. The shell hook holds
such a command once and names the other session, and `langspan commit --mine`
is the safe alternative.

```mermaid
flowchart LR
    Tree["Shared working tree<br/>edits by A and B"] -->|"line journal: who wrote what"| Plan["commit --mine<br/>for session A"]
    Plan -->|"A's whole files and A's hunks"| Commit["Commit on the branch"]
    Plan -.->|"B's hunks stay"| Tree
```

*Figure 1. `langspan commit --mine` builds the commit from the session's own
lines. The other session's changes stay in the working tree.*

LangSpan records which session wrote which lines. `langspan commit --mine -m
"Fix the parser"` commits whole files that are all the session's, and only the
session's hunks of files that also hold another session's changes. It builds
the commit in a private index from `HEAD`, so nothing anyone else staged rides
along. The branch moves only if no other commit landed meanwhile.

If a hunk mixes two sessions' lines, the command reports it and commits the
rest. See [commits in a shared checkout](../usage/commits-in-a-shared-checkout.md)
for the options and exit codes.

## A typical day

1. Start each agent session in the same checkout.
2. Let the hooks brief each agent and refuse overlapping edits.
3. Ask each agent to commit with `langspan commit --mine`.
4. Ask each agent to run `langspan land` to put its commits on the integration
   branch. [Land and promote](land-and-promote.md) shows what happens next.

To watch all sessions, run `langspan dashboard --open`
([the live dashboard](../usage/the-live-dashboard.md)).

## An agent doesn't push to the default branch

In a hooked session, an agent's `git push` that would update the remote's
default branch doesn't run. The hook refuses it and names the landing command
to run instead ([checks and landing](../usage/checks-and-landing.md#an-agents-push-to-the-default-branch)).
