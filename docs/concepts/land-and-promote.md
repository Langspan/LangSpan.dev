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

## Declare the branch and the gate

The repository commits one file that names the integration branch and the
gate, the command every landing must pass:

```json
{"version": 1, "onto": "trunk", "gate": ["sh", "scripts/land-gate.sh"]}
```

`land` reads the gate from the integration branch as fetched, so a commit
can't change the gate it lands under. In a recorded run of 0.16.0, a session
landed one commit this way:

```text
$ langspan land 40997ee --session claude-code.carol
Landed 050db4eafc9a245942489bb61324569bd2eb6db4 on origin/trunk, on check lsh1-check-47a8a55e234533989099da83bfc364a8 for exactly its tree. Your local branches were not changed.
LANDED 050db4eafc9a245942489bb61324569bd2eb6db4 on origin/trunk: 1 commit(s), the gate passed on exactly its tree.
```

## Land your commits

`langspan land` takes the session's `commit --mine` commits, replays them in
memory onto the newest integration branch tip and runs the gate on the result.
It pushes only if the gate passes, never forces, and doesn't touch your working
tree. If another agent is landing, `land` waits for the push turn, one landing
at a time per branch.

If the gate fails, the command prints the end of its output and pushes nothing.
Fix the cause and land again.

### The push turn

Two agents landing at once would test one tip and push onto another. The
push turn makes landings on one branch take turns, first come first served.

```mermaid
sequenceDiagram
    participant A as Agent A: land
    participant B as Agent B: land
    participant C as Coordinator
    participant R as Integration branch
    A->>C: take the push turn
    C-->>A: turn granted
    B->>C: take the push turn
    C-->>B: wait in line
    A->>R: fetch, replay, run the gate, push
    A->>C: give the turn back
    C-->>B: turn granted
    B->>R: fetch A's tip, replay, run the gate, push
```

*Figure 2. B waits for A's landing, then replays its commits onto the tip that
includes A's, so the gate always runs on what is pushed.*

Landings that wait while a gate runs go together: the next one to get the
turn gates all of them in one run, and splits the batch in halves to find a
change that fails the gate, so one change can't hold back the rest. See
[landings in batches](../usage/checks-and-landing.md#landings-in-batches).

A landing waits for the turn up to `--wait-s` seconds (default 240), then
exits 7 if it didn't get it. The turn lasts 60 seconds from each renewal, so a
landing whose process ended holds it for at most a minute. If the push is
refused because the branch moved, `land` combines again and retries, up to 3
attempts.

## Promote the integration branch

`langspan promote` opens or updates the one pull request from the integration
branch to the default branch, using your signed-in `gh`. In repositories
without the separate promotion policy, `--merge`
asks GitHub to merge once every check the default branch requires has
passed on that commit. The default
branch's own rules, such as reviews, still apply.

On a busy integration branch, each landing would restart the pull request's
checks, and a long CI run might never finish on one head. With `"snapshot":
true` in `land.json`, the pull request comes from `promote/COMMIT` instead: a
new branch at one head, pushed once and never forced, so its checks run to
the end while landings go on. A failed snapshot is closed and the newest head
gets the next one. Otherwise `promote` pushes nothing.

The pull request's title is a [Conventional Commits](https://www.conventionalcommits.org/)
message (`feat: land 12 change(s) from trunk`), so release tools that read
the squash commit see a release-worthy type. For a squash promotion,
`"commit_override": true` adds a `BEGIN_COMMIT_OVERRIDE` block listing each
landed conventional subject. With a merge commit, release-please reads the
landed commits directly.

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

*Figure 3. A failed check on the integration branch's head holds landings. A
later head that passes lifts the hold.*

When `promote` finds a failed check, it tells the coordinator. A held landing
pushes nothing, exits 7 and names the red commit. To land a fix while the line
is stopped, end its commit message with the red commit's ID, at least seven
digits:

```text
Fixes-promotion: 3f9c2a1
```

The hold lifts when `promote` finds every check passed on a later head. Open the
[terminal workspace](../usage/the-live-dashboard.md#watch-from-a-terminal) with
`langspan` to see what needs your attention. For options, exit codes and examples, see
[checks and landing](../usage/checks-and-landing.md#promote-the-integration-branch-with-one-pull-request).

With `.langspan/promotion.json`, GitHub’s trunk postsubmit and independent
full verification also govern promotion. The follower disables outstanding
auto-merges, records a red or unreadable result, and waits through the repair.
Closing the issue and passing full verification on the repaired tip lets the
follower resume snapshot publication. On a qualified branch, GitHub checks the
merge group and the follower reconciles queue membership after a restart.
Production activation requires the scratch drill in [ADR 0065](../adr/0065-delivery-pipeline.md#promotion-cutover).

## Limits

`promote` works only with a `github.com` remote. The tests run it against real
Git with a stand-in for `gh`; no run against GitHub is recorded in these docs.
