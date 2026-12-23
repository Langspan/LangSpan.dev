# Land on the integration branch

**For:** developers and maintainers who want agents' commits to reach a
shared branch without a broken build in between.
**Covers:** `langspan land`, the gate it runs and the push turn.

Agents don't push to the integration branch themselves. Each agent lands its
commits on it with `langspan land`. The branch can be the default branch, and
usually is. The repository declares the branch, the gate and the remote in
`.langspan/land.json`
([ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md)).

```mermaid
flowchart LR
    Commits["Session commits<br/>from commit --mine"] -->|"langspan land"| Gate{"Gate passes<br/>on the exact result?"}
    Gate -->|"yes: pushes"| Integ["Integration branch"]
    Gate -->|"no: pushes nothing"| Fix["Agent fixes and lands again"]
```

*Figure 1. A landing pushes only when the declared gate passes on exactly the
tree it would push.*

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

## When the default branch takes only pull requests

`langspan ship BRANCH COMMIT... --pr` puts the commits on a branch and opens
or updates its pull request. See
[Ship commits and open a pull request](../usage/checks-and-landing.md#ship-commits-and-open-a-pull-request).

Earlier versions could carry an integration branch to the default branch with
`langspan promote`. That was removed: see
[what a repository that used it sees](../usage/checks-and-landing.md#promotion-was-removed).
