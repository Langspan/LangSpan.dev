# Land on the integration branch

**For:** developers and maintainers who want agents' commits to reach a
shared branch without a broken build in between.
**Covers:** `langspan land` and the check it runs.

Agents don't push to the integration branch themselves. An agent's commits wait on the project line. Without a remote or your
agreement to push, or when automatic landing is off, use `langspan line land`
to fast-forward your checkout without running a check or pushing.

With automatic landing on and your agreement to push, LangSpan checks and
pushes the waiting commits. From your checkout an agent can submit named
commits with `langspan land`. Both routes use the same check. The branch can be the default branch, and
usually is. The repository declares the branch, the check and the remote in
`.langspan/land.json`
([ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md)).

```mermaid
flowchart LR
    Commits["Commits<br/>from commit --mine"] -->|"langspan land"| Gate{"Check passes<br/>on the exact result?"}
    Gate -->|"yes: pushes"| Integ["Integration branch"]
    Gate -->|"no: takes that one out"| Fix["Agent repairs and lands again"]
```

*Figure 1. A landing pushes only what the declared check passed on.*

## Declare the branch and the check

The repository commits one file that names the integration branch and the
check every landing must pass:

```json
{"version": 1, "onto": "main", "gate": ["sh", "scripts/land-gate.sh"]}
```

`land` reads the check from the integration branch as fetched, so a commit
can't change the check it lands under.

## Land your commits

```text
$ langspan land 4d4ab73
4d4ab73 "count the open sessions" is on main.
```

`langspan land` applies the commits in Git's object store onto the newest state
of the branch and runs the check on exactly that. It pushes only what passes,
never forces, and doesn't touch your working tree.

Landings on one branch go one after another. Commits that wait while a check
runs are checked together next. When that check fails, `land` finds the commit
that breaks it, takes only that one out and lands the rest, so one change can't
hold back the others. If the branch moved during the check, it applies the
commits again and checks again.

[Checks and landing](../usage/checks-and-landing.md#land-your-own-commits-under-the-repositorys-gate) has every key
of the file and every answer.
