# LangSpan mission

Let several coding agents work on one repository at the same time, know what
the others are doing, and get their work onto the main branch without breaking
each other. People decide what to build and review the result.

LangSpan does two jobs: coordination while agents edit, and landing. A feature
that serves neither doesn't belong in it.

## The problem

Each agent sees only its own part of the work. One changes a function while
another writes a call to its old form. Both edits can merge without a conflict
and still break the build. People then carry messages between sessions, repair
the result, or let the agents work one at a time.

Knowing who touches a file isn't enough. The agent has to hear it before the
edit it would change, and has to know what the change means for its own work.

## What success means

Compare repeated runs with and without LangSpan, with the same tasks, starting
code, agent versions and permission settings. Keep failed and unfinished runs.
Report each result and the sample size.

| Measure | Evidence to keep |
| --- | --- |
| Information before the decision | The other work, its delivery and the receiving session's next relevant action, in order. Include late and missing news. |
| A useful response | A read, a changed edit, a new check or a choice of other work that answers that news. Receipt alone isn't a response. |
| Repair | Edits and time spent on duplicate or incompatible work. |
| Relay by people | Messages people write to carry state between sessions. |
| Work in parallel | Time to a working combined result, and waits or refusals that weren't needed. |
| Cost | Tokens and money per accepted change. LangSpan costs tokens, because agents read what the others did. |
| Quality | The same checks and review in both runs, with regressions counted. |

A run succeeds when repair or relay goes down and nothing else gets worse. An
agent that answers a notice is not proof of that, and a noisier workflow
counts against LangSpan even when every message arrives.

Nobody has yet shown a gain in delivery time or cost with an outside team.
