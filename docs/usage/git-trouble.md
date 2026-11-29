# Git trouble before and after

`git-trouble` gives a baseline for comparing weeks before and after you
adopted LangSpan: how often your history records reverts and merges that
name a conflict, and how often the hooks saw agents' Git commands hit a
conflict, a rejected push or a revert. Every figure is computed on this
machine. Nothing is sent anywhere, and there is no hosted report.

```text
$ langspan git-trouble demo --weeks 4
week      commits  reverts  conflict_merges
2027-W10  42       1        2
2027-W11  37       0        1
2027-W12  51       2        3
2027-W13  29       0        0
Seen in agents' shells since 2027-03-01: 3 conflicts, 1 rejected push, 1 revert
```

## The weekly history counts

The rows come from `git --no-optional-locks log` of the workspace's checkout
(its `HEAD`), one ISO week at a time: Monday to Sunday in UTC, by committer
date, the newest week first. `--weeks N` sets how many, from 1 to 104; the
default is 26. Each row counts:

- `commits`: every commit of that week;
- `reverts`: commits whose subject starts with `Revert `;
- `conflict_merges`: merge commits whose subject says "conflict". Git's own
  merge message does not; a team that writes "resolve conflicts" in its
  merge subjects is counted, and one that doesn't shows 0 here.

At most 20,000 commits are read and all the weeks' `git log` runs share 10
seconds. Past either bound the newest weeks are kept and the older ones are
partial or missing, and the text says so. `--json` sets
`coverage.truncated` or `coverage.timed_out`. Git reads only the local
repository; no remote is contacted, and no subject is kept or printed.

## The live counts

After each `Bash` call on Claude Code or Codex, the hook reads the command's
words and its result, in memory: at most the first 64 KiB of the output.
It records a conflict when a `pull`, `merge`, `rebase`, `cherry-pick`,
`stash pop` or `revert` did not succeed and Git printed a `CONFLICT (`
line; a rejected push when a `push` did not succeed and Git printed
`! [rejected]` or `! [remote rejected]`; and a revert when a `revert` made
a commit. Codex gives no exit status, so Git's lines alone decide there.
Only the kind and the Git verb are kept, as the `git_trouble_observed` event;
the command, its output and commit subjects are never stored, never logged
and never shown to the model. Gemini CLI and Cursor are not read yet: their
shell results have not been recorded from a real host.

The line counts the workspace's newest 100,000 of those events, from the
first one's day. A Git that prints translated messages is not read.

## JSON

`--json` prints `weeks` (each `week`, `commits`, `reverts`,
`conflict_merges`, oldest first), `live` (`conflicts`, `rejected_pushes`,
`reverts`, and `since_ms`, the wall time of the first one counted, when its
coordinator's clock was anchored; `older_unread` when more were recorded
than were read) and `coverage` (`truncated`, `timed_out`). The coordinator
must be running; without it the command fails rather than show a partial
figure.

The protocol read is `git_trouble` (capability `git_trouble`, [ADR
0037](../adr/0037-protocol-capabilities.md)); the decision is [ADR 0019's
H10](../adr/0019-person-facing-surfaces-and-usage-accounting.md).
