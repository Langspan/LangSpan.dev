# Land and promote

**For:** developers and maintainers who want agents' commits to reach the
default branch without a broken build in between.
**Covers:** `langspan land`, `langspan promote`, and the hold that stops
landings while the integration branch is red.

Agents don't push to the default branch. Each agent lands its commits on an
integration branch, and one pull request carries the integration branch to the
default branch. The repository declares the branch, the gate and the remote in
`.langspan/land.json`
([ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md)).

```mermaid
flowchart LR
    Commits["Session commits<br/>from commit --mine"] -->|"langspan land"| Gate{"Gate passes<br/>on the exact result?"}
    Gate -->|"yes: pushes"| Integ["Integration branch"]
    Gate -->|"no: pushes nothing"| Fix["Agent fixes and lands again"]
    Integ -->|"langspan promote"| PR["One pull request"]
    PR -->|"checks pass, review rules apply"| Default["Default branch"]
    Default -->|"release process"| Release["Release"]
```

*Figure 1. A landing pushes only when the declared gate passes on exactly the
tree it would push. `promote` keeps one pull request open from the integration
branch to the default branch.*

## Land your commits

`langspan land` takes the session's `commit --mine` commits, replays them in
memory onto the newest integration branch tip and runs the gate on the result.
It pushes only if the gate passes, never forces, and doesn't touch your working
tree. If another agent is landing, `land` waits for the push turn, one landing
at a time per branch.

If the gate fails, the command prints the end of its output and pushes nothing.
Fix the cause and land again.

## Promote the integration branch

`langspan promote` opens or updates the one pull request from the integration
branch to the default branch, using your signed-in `gh`. With `--merge`, it
asks GitHub to merge once every check on that commit has passed. `promote`
never pushes. The default branch's own rules, such as reviews, still apply.

## Stop the line

A red integration branch shouldn't collect more landings on top of the failure.
While it is red, `land` holds every commit except a fix.

```mermaid
stateDiagram-v2
    [*] --> Open
    Open --> Red: promote finds a failed check
    Red --> Red: land holds commits that don't fix it
    Red --> Open: promote finds every check passed on a later head
    Open --> Open: land pushes if the gate passes
```

*Figure 2. A failed check on the integration branch's head holds landings. A
later head that passes lifts the hold.*

When `promote` finds a failed check, it tells the coordinator. A held landing
pushes nothing, exits 7 and names the red commit. To land a fix while the line
is stopped, end its commit message with the red commit's ID, at least seven
digits:

```text
Fixes-promotion: 3f9c2a1
```

The hold lifts when `promote` finds every check passed on a later head. The
[live dashboard](../usage/the-live-dashboard.md) shows a held landing in its
session's lane. For options, exit codes and examples, see
[checks and landing](../usage/checks-and-landing.md#promote-the-integration-branch-with-one-pull-request).

## Limits

`promote` works only with a `github.com` remote. The tests run it against real
Git with a stand-in for `gh`; no run against GitHub is recorded in these docs.
