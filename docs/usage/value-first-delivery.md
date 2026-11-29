# Deliver value first

A team that lets agents write code can finish changes faster than it can
choose, review and release them. This page gives six rules that keep the
flow of finished work steady, and names the LangSpan command or page that
puts each one into practice. [Development process](../development-process.md#value-first-delivery)
holds the limits that apply to this repository.

## 1. Rank work by the cost of waiting, divided by its size

Do the item that loses the most value per day of delay for the least effort
first. Score each open issue for its value, how soon it matters and the risk
it removes, add the three, and divide by its size. The highest score goes
first.

To put it into practice, commit `.langspan/wsjf.json` to the landing branch.
The dashboard's Backlog section lists the ten open issues with the highest
score, by issue number. See [the Value view](the-live-dashboard.md) and the
`github.ranking` field described there.

## 2. Work in small batches

A small change reaches review sooner, conflicts less and is cheaper to undo.
Land each change on its own, and promote as soon as the integration branch
is green rather than waiting for more.

- [`langspan land`](checks-and-landing.md#land-your-own-commits-under-the-repositorys-gate)
  puts one session's commits on the integration branch after the
  repository's gate passes.
- [`langspan promote`](checks-and-landing.md#promote-the-integration-branch-with-one-pull-request)
  reports its batch: how many landings it carries and how long ago the
  oldest landed. The pull request records it, and a batch over `max_batch`
  in `.langspan/land.json` (20 landings by default) prints a warning.
- The Value view's delivery performance section reports the batch size, the
  median number of landings per promotion. A rising number means releases
  are getting larger.

## 3. Limit work in progress

Finish before you start. Open work that waits is value you have paid for and
can't use.

The limits for this repository are in
[Development process](../development-process.md#work-in-progress). LangSpan
enforces the shared-checkout side of them: each session lands only its own
lines, and one landing holds the turn at a time
([commits in a shared checkout](commits-in-a-shared-checkout.md)).

To limit how many sessions work in one area at once, give the work-mix file
below a limit per area. The Value view then counts the sessions working now
by the area of the issue each one's latest prompt names (its `area:` label on
GitHub, with GitHub data on), and marks an area over the limit. The view
reports the limit; it doesn't stop a session from starting.

A session is told too. When its prompt names an issue in an area that already
holds `per_area` other active sessions, its next briefing adds one line: the
area, the limit and the sessions in it, with `.langspan/work-mix.json` as the
source. It is a notice, not a block. The hook never runs `gh` or reads the
policy: with GitHub data on, the dashboard keeps each issue's area and the
policy's limit in `issue-areas.json` in the state directory, and the hook
reads that. Without the dashboard's file, a `wip` limit or an issue in the
prompt, nothing is said.

## 4. Agree a work mix

Decide what share of landings goes to features, bug fixes and enablers
(tests, docs, refactors, chores and CI), so none of them crowds out the
others.

To declare it, commit `.langspan/work-mix.json` to the landing branch, such
as `{"version": 2, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "wip":
{"per_area": 1}}`. Version 1 has no `wip`. The Value view's Work mix section
compares the last 24 hours and 7 days with that target. Without the file, it
uses 70, 20 and 10 and no limit per area. A landing's kind comes from its
Conventional Commits type; the kind of an issue a session works on comes from
its `type:` label (`type: story` is a feature, `type: enabler` an enabler,
and `bug` or `type: bug` a bug).

## 5. Stop the line on red

When a check fails on the integration branch, fix it before adding anything
else. Adding changes to a red branch hides which one broke it.

[`langspan promote`](checks-and-landing.md#promote-the-integration-branch-with-one-pull-request)
reports the failed check to the coordinator, and `langspan land` then holds
every commit except one whose message says it fixes the failure. See
[Stop the line while the integration branch is red](checks-and-landing.md#stop-the-line-while-the-integration-branch-is-red).

## 6. Done means released

A change that no release contains has delivered nothing yet. Count it as
waiting, and shorten the wait.

`langspan promote --merge` merges the pull request from the integration
branch once every check on it has passed. The Value view's Value delivered
section counts the features and fixes in releases, the ones still waiting
and how long the oldest has waited. It also reports lead time from landing
to release.

## What the Value view does and doesn't show

The Value view reads Git, and GitHub when you turn it on. It reports counts
and times, and it doesn't judge whether the work was worth doing. Use it to
see whether a rule is holding, then decide with the team what to change.
