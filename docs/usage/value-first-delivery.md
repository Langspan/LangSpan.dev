# Deliver value first

**For:** teams whose agents finish changes faster than the team can choose,
review and release them.
**Covers:** six rules that keep the flow of finished work steady, and the
LangSpan command or page that puts each one into practice.
**Before you start:** a repository with a landing branch
([checks and landing](checks-and-landing.md)) and, for the counts, the
[live dashboard](the-live-dashboard.md).

For work on LangSpan itself, use the repository's
[backlog order](../development-process.md#backlog) and
[work-in-progress limits](../development-process.md#work-in-progress).

| Rule | In practice |
| --- | --- |
| 1. Rank work by the cost of waiting, divided by its size | `.langspan/wsjf.json` and the dashboard's Backlog section |
| 2. Work in small batches | `langspan land`, `langspan promote` and the batch size |
| 3. Limit work in progress | One landing at a time, and `wip` in `.langspan/work-mix.json` |
| 4. Agree a work mix | `.langspan/work-mix.json` and the Work mix section |
| 5. Stop the line on red | `langspan promote` reports, `langspan land` holds |
| 6. Done means released | `langspan promote --merge` and the Value delivered section |

## 1. Rank work by the cost of waiting, divided by its size

Do the item that loses the most value per day of delay for the least effort
first. Score each open issue for its value, how soon it matters and the risk
it removes. Add the three, and divide by its size. The highest score goes
first.

To put it into practice, commit `.langspan/wsjf.json` to the landing branch.
The dashboard's Backlog section lists the ten open issues with the highest
score, by issue number. See [the Value view](the-live-dashboard.md) and the
`github.ranking` field described there.

## 2. Work in small batches

A small change reaches review sooner, conflicts less and is cheaper to undo.
Land each change on its own, and promote as soon as the integration branch is
green rather than waiting for more.

| Tool | What it does |
| --- | --- |
| [`langspan land`](checks-and-landing.md#land-your-own-commits-under-the-repositorys-gate) | Puts one session's commits on the integration branch after the repository's gate passes. |
| [`langspan promote`](checks-and-landing.md#promote-the-integration-branch-with-one-pull-request) | Reports its batch: how many landings it carries and how long ago the oldest landed. The pull request records it. A batch over `max_batch` in `.langspan/land.json` (20 landings by default) prints a warning. |
| The Value view's delivery performance section | Reports the batch size, the median number of landings per promotion. A rising number means releases are getting larger. |

## 3. Limit work in progress

Finish before you start. Open work that waits is value you have paid for and
can't use.

The limits for this repository are in
[Development process](../development-process.md#work-in-progress). LangSpan
enforces the shared-checkout side of them: each session lands only its own
lines, and one landing holds the turn at a time
([commits in a shared checkout](commits-in-a-shared-checkout.md)).

### A limit per area

To limit how many sessions work in one area at once, give the
[work-mix file](#4-agree-a-work-mix) a limit per area (`wip.per_area`). The
Value view then counts the sessions working now by the area of the issue each
one's latest prompt names: its `area:` label on GitHub, with GitHub data on.
It marks an area over the limit. The view reports the limit; it doesn't stop
a session from starting.

```mermaid
flowchart LR
    Dash["Dashboard, GitHub data on"] -->|"writes areas and limit"| File["issue-areas.json<br/>in the state directory"]
    Hook["Session's hook"] -->|"reads"| File
    Hook -->|"prompt names an issue<br/>in a full area"| Brief["One line in the<br/>next briefing"]
```

*Figure 1. The dashboard records each issue's area and the limit; a session's
hook reads that file and adds one line to the next briefing when the
session's issue is in a full area.*

A session is told too. When its prompt names an issue in an area that already
holds `per_area` other active sessions, its next briefing adds one line: the
area, the limit and the sessions in it, with `.langspan/work-mix.json` as the
source. It is a notice, not a block.

The hook never runs `gh` or reads the policy; it reads only
`issue-areas.json`. Without the dashboard's file, a `wip` limit or an issue in
the prompt, nothing is said.

## 4. Agree a work mix

Decide what share of landings goes to features, bug fixes and enablers
(tests, docs, refactors, chores and CI), so none of them crowds out the
others.

To declare it, commit `.langspan/work-mix.json` to the landing branch:

```json
{"version": 2, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "wip": {"per_area": 1}}
```

| Field or case | Meaning |
| --- | --- |
| `mix` | The target share of landings per kind, in percent. |
| `wip.per_area` | The limit per area. Version 1 has no `wip`. |
| No file | 70, 20 and 10, and no limit per area. |
| The Work mix section | Compares the last 24 hours and 7 days with the target. |

| Kind of | Comes from |
| --- | --- |
| A landing | Its Conventional Commits type. |
| An issue a session works on | Its `type:` label: `type: story` is a feature, `type: enabler` an enabler, and `bug` or `type: bug` a bug. |

## 5. Stop the line on red

When a check fails on the integration branch, fix it before adding anything
else. Adding changes to a red branch hides which one broke it.

```mermaid
flowchart LR
    Promote["langspan promote"] -->|"reports the failed check"| Coord["Coordinator"]
    Land["langspan land"] -->|"asks"| Coord
    Coord -->|"commit says it fixes the failure"| Lands["Lands"]
    Coord -->|"any other commit"| Held["Held"]
```

*Figure 2. Once `langspan promote` reports a failed check, `langspan land`
holds every commit except one whose message says it fixes the failure.*

See
[stop the line while the integration branch is red](checks-and-landing.md#stop-the-line-while-the-integration-branch-is-red).

## 6. Done means released

A change that no release contains has delivered nothing yet. Count it as
waiting, and shorten the wait.

`langspan promote --merge` merges the pull request from the integration branch
once every check on it has passed. The Value view's Value delivered section
counts the features and fixes in releases, the ones still waiting and how long
the oldest has waited. It also reports lead time from landing to release.

## What the Value view does and doesn't show

The Value view reads Git, and GitHub when you turn it on. It reports counts
and times; it doesn't judge whether the work was worth doing. Use it to see
whether a rule is holding, then decide with the team what to change.

## Check that it worked

Open the [live dashboard](the-live-dashboard.md). With `.langspan/wsjf.json`
and `.langspan/work-mix.json` on the landing branch, the Backlog and Work mix
sections use them instead of the defaults.

## Next steps

- [Checks and landing](checks-and-landing.md)
- [The live dashboard](the-live-dashboard.md)
- [Tokens per merged change](tokens-per-merged-change.md)
