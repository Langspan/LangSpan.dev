# Git trouble before and after

**For:** developers who want a baseline for comparing the weeks before and
after they adopted LangSpan.
**Covers:** `langspan git-trouble`: the weekly history counts of reverts and
conflict merges, the live counts of Git trouble seen in agents' shells, and
its `--json` fields.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)) and a registered
workspace.

Every figure is computed on this machine. Nothing is sent anywhere, and there
is no hosted report.

## Run it

This run is langspan 0.16.0 on a clone of the LangSpan repository at
`v0.16.0`, registered as workspace `langspan`, on 29 November 2026. No agent
ran Git there, so the shell counts are 0:

```text
$ langspan git-trouble langspan --weeks 4
week      commits  reverts  conflict_merges
2026-W45  0        0        0
2026-W46  0        0        0
2026-W47  0        0        0
2026-W48  350      0        0
Seen in agents' shells: 0 conflicts, 0 rejected pushes, 0 reverts
```

| Option | Effect |
| --- | --- |
| `--weeks N` | How many weeks, from 1 to 104; the default is 26. |
| `--json` | Prints the fields listed under [JSON](#json). |

## The weekly history counts

The rows come from `git --no-optional-locks log` of the workspace's checkout
(its `HEAD`), one ISO week at a time. A week runs Monday to Sunday in UTC, by
committer date, and the oldest week comes first.

| Column | Counts |
| --- | --- |
| `commits` | Every commit of that week. |
| `reverts` | Commits whose subject starts with `Revert `. |
| `conflict_merges` | Merge commits whose subject says "conflict". |

Git's own merge message does not say "conflict". A team that writes "resolve
conflicts" in its merge subjects is counted, and one that doesn't shows 0
here.

| Bound | Past it |
| --- | --- |
| 20,000 commits read | The newest weeks are kept, the older ones are partial or missing, the text says so, and `--json` sets `coverage.truncated`. |
| 10 seconds shared by all the weeks' `git log` runs | The same, with `coverage.timed_out`. |

Git reads only the local repository; no remote is contacted, and no subject is
kept or printed.

## The live counts

```mermaid
flowchart LR
    Bash["Bash call on<br/>Claude Code or Codex"] -->|"command words and<br/>first 64 KiB of output"| Hook["Post hook, in memory"]
    Hook -->|"Git trouble seen:<br/>kind and Git verb only"| Event["git_trouble_observed"]
    Event -->|"newest 100,000"| Line["Seen in agents' shells"]
```

*Figure 1. The post hook reads a shell call's words and output in memory, keeps
only the kind of trouble and the Git verb as an event, and the last line of
the report counts those events.*

After each `Bash` call on Claude Code or Codex, the hook reads the command's
words and its result, in memory: at most the first 64 KiB of the output.

| Recorded as | When |
| --- | --- |
| A conflict | A `pull`, `merge`, `rebase`, `cherry-pick`, `stash pop` or `revert` did not succeed and Git printed a `CONFLICT (` line. |
| A rejected push | A `push` did not succeed and Git printed `! [rejected]` or `! [remote rejected]`. |
| A revert | A `revert` made a commit. |

Codex gives no exit status, so Git's lines alone decide there. Other hosts'
shell results are not read yet.

Only the kind and the Git verb are kept, as the `git_trouble_observed` event.
The command, its output and commit subjects are never stored, never logged
and never shown to the model.

The line counts the workspace's newest 100,000 of those events, from the
first one's day. A Git that prints translated messages is not read.

## JSON

`--json` prints these fields:

| Field | Holds |
| --- | --- |
| `weeks` | Each `week`, `commits`, `reverts` and `conflict_merges`, oldest first. |
| `live` | `conflicts`, `rejected_pushes` and `reverts`; `since_ms`, the wall time of the first one counted, when its coordinator's clock was anchored; `older_unread` when more were recorded than were read. |
| `coverage` | `truncated` and `timed_out`. |

The coordinator must be running; without it the command fails rather than
show a partial figure.

The protocol read is `git_trouble` (capability `git_trouble`, [ADR
0037](../adr/0037-protocol-capabilities.md)); the decision is [ADR 0019's
H10](../adr/0019-person-facing-surfaces-and-usage-accounting.md).

## Check that it worked

Run `langspan git-trouble WORKSPACE --weeks 4`. It prints one row per week,
oldest first, and ends with the line "Seen in agents' shells".

## Next steps

- [Refusals this month](refusals-this-month.md)
- [Person touches per merged change](person-touches-per-merged-change.md)
- [The day so far](the-day-so-far.md)
