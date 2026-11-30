# Person-touches per merged change

**For:** teams that want to know how often a person stepped in on each merged
pull request.
**Covers:** running `scripts/evidence-report.py`, what counts as a touch, the
report, and saving and replaying what was read.
**Before you start:** a LangSpan source checkout (the script is not part of
the `langspan` binary), `python3` 3.9 or later, and `gh`, signed in.

## Run the report

The script counts the touches on each merged pull request of a GitHub
repository, by week, and prints the result as Markdown:

```sh
python3 -I -B scripts/evidence-report.py --repo OWNER/NAME --person LOGIN \
  --since 2026-11-01 --save touches.json > touches.md
python3 -I -B scripts/evidence-report.py --from touches.json --person LOGIN
```

```mermaid
flowchart LR
    GH["GitHub"] -->|"gh pr list, gh issue list"| Script["evidence-report.py"]
    Script -->|"--save FILE"| Saved["touches.json<br/>logins and times, no text"]
    Saved -->|"--from FILE"| Script
    Script -->|"Markdown on stdout"| Report["touches.md"]
```

*Figure 1. The script reads GitHub through `gh`, or a file it saved earlier,
and prints the report; the saved file keeps logins and times but no text.*

| Option | Effect |
| --- | --- |
| `--repo OWNER/NAME` | The GitHub repository to read. |
| `--person LOGIN` | A login whose actions count; can be repeated. Logins are compared without regard to case, as on GitHub. |
| `--since YYYY-MM-DD` | Counts pull requests merged on or after that date. |
| `--limit N` | The newest merged pull requests to read: 500 by default, at most 1,000. |
| `--save FILE` | Writes what was read. |
| `--from FILE` | Reports from that file without calling GitHub. |

## What counts as a touch

Only the logins named with `--person` are people. Bots, review apps and other
logins are not counted. One touch is any of these by a named person:

| Kind | What GitHub recorded |
| --- | --- |
| `merge` | The person is named as having merged the pull request. |
| `approval` | A review with state `APPROVED`. |
| `review` | Any other review. |
| `comment` | A conversation comment on the pull request. |
| `commit` | A commit authored by the person with no agent author (`noreply@anthropic.com`), other than a merge (headline starting `Merge `). |
| `needs-owner` | Once per pull request that has, or closes an issue in the same repository that has, the `needs-owner` label. A closed issue in another repository is not looked up. |

A review or comment whose body contains "Generated with [Claude Code]" was
posted by an agent through the person's account and is not counted. One an
agent posted without that line is counted, so the figure can only be too
high, never too low, for that reason.

## The report

The report has a table by ISO week of the merge (UTC), and one row per pull
request: merged changes, touches, touches per change and each kind's count.

| Aspect | Detail |
| --- | --- |
| Source | Each count comes from GitHub's records alone; no text is read for meaning and no model is asked. |
| What it prints | Numbers, dates and the logins given, in lowercase. No title, comment or other repository text. |
| Scope | Its first lines state that the counts reflect the whole process (LangSpan plus planning, reservations and the merge queue), not LangSpan alone. |
| Limit reached | It says "the newest N only". |

## What it reads

It reads the newest 500 merged pull requests (`--limit`), plus up to 1,000
`needs-owner` issues. Both are GET requests through `gh pr list` and
`gh issue list`, with gh's own sign-in; the script reads no token. Reviews,
comments and commits are those gh returns for each pull request.

`--save FILE` writes, for each pull request, its number, merge time, who
merged it, labels and the issues it closes in the same repository. It also
writes each review's, comment's and commit's author logins, with whether it
was an agent's. It keeps no text. `--from FILE` reads that file, so the same
file gives the same report.

| Error | Cause |
| --- | --- |
| "save it again with --save" | The file is from another version of the script. |
| Exit status 2, saying which | gh failed, or a file can't be read. |

## Check that it worked

Open `touches.md`. Its first lines state the scope, and each week's row gives
the touches per merged change.

## Next steps

- [Tokens per merged change](tokens-per-merged-change.md)
- [Refusals this month](refusals-this-month.md)
