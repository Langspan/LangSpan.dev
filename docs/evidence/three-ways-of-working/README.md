# Three ways of working, the same tasks

**For:** anyone who wants to know what LangSpan adds when several agents work
at once.
**Covers:** a comparison of LangSpan, plain Git worktrees and one shared
folder, made on 26 December 2026.

## What we did

Four Claude Code agents worked at a time, each on two small tasks in a row. The
eight tasks were in LangSpan's own code, such as a clearer error message or a
stricter test.

Each set of eight tasks was done three times from the same starting point:

- **LangSpan:** its hooks, its own folder for each agent and its landing, but
  without its optional skills. The agents only commit. LangSpan runs the check
  and pushes.
- **Worktrees:** each agent makes its own worktree, runs the check and brings
  its work to main itself.
- **One shared folder:** all agents work in one folder, and each one runs the
  check, commits and pushes itself.

There were three sets with different tasks, so nine rounds. The model, the
settings, the tasks and the check were the same. Only the last paragraph of each
request differed: it said how to bring work to main. We fixed the rules before
the first of these rounds, and nobody helped an agent that got stuck.

## What came out

Minutes until the last task that made it was on main. A star marks a round in
which one of the eight tasks didn't make it:

| | First set | Second set | Third set | Average |
|---|---|---|---|---|
| LangSpan | 6.6 | 6.4* | 7.5 | 6.8 |
| One shared folder | 7.7 | 7.5 | 7.1 | 7.4 |
| Worktrees | 9.5* | 10.0* | 10.9 | 10.1 |

Over all three sets:

| | Tasks on main | Tokens | Tokens per task on main |
|---|---|---|---|
| LangSpan | 23 of 24 | 20.7 million | 0.90 million |
| One shared folder | 24 of 24 | 22.8 million | 0.95 million |
| Worktrees | 22 of 24 | 24.4 million | 1.11 million |

Two AI readers, Antigravity and Codex, then judged every result without knowing
where it came from. Both found every task that was on main done as asked. In
all nine rounds the whole test suite passed except for one test, which fails at
the starting point too because it checks a setting of the test project.

## What it shows

- **LangSpan was faster than worktrees in every set**, by about a third on
  average. It also used fewer tokens per finished task in every set.
- **Between LangSpan and one shared folder there is no clear difference.**
  LangSpan was faster in two sets, but in one of those it finished one task
  fewer. In the third set it was slower.
- **The three missing tasks have one cause.** Claude Code asks before it runs
  Git in another folder or moves there, and nobody was there to answer. The
  question came up most often with LangSpan and least often in the shared
  folder.

In one set, an agent renamed a helper while another was still using the old
name. Git merged both without a conflict, but the result didn't compile.
LangSpan's check kept it off main, and the agent repaired it. The other two
setups finished these two tasks as well, except that with worktrees the rename
never reached main.

## What it doesn't show

This was one project, one computer, one tool and small tasks. LangSpan was
built with this kind of work, and always ran last in its set, because its result
was the start of the next one. One of its repairs was finished while the first
round of the first set, with worktrees, was already running.

There were earlier rounds with other tasks. We don't count them, because the
agents with LangSpan could see finished work in the project's history:

| | Tasks on main | Minutes |
|---|---|---|
| LangSpan, two rounds | 7 of 8 each | 9.4 each |
| One shared folder | 8 of 8 | 11.3 |
| Worktrees | 8 of 8 | 12.4 |

One more round with worktrees was thrown away because our own test setup was
broken.

Used: LangSpan built from commit `dbd8ecde6`, and Claude Code 2.1.358.
