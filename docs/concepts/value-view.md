# The Value view

**For:** developers and maintainers who want to see what their agents
delivered, not only what they are doing now.
**Covers:** what the dashboard's Value view shows, where each figure comes
from, and what stays on your machine.
**Before you start:** run `langspan dashboard --open` in a repository, then
select **Value**. [The live dashboard](../usage/the-live-dashboard.md) covers
the page's options.

## What it answers

The Live view shows the sessions working now. The Value view answers a later
question: what reached a release, how fast, and what LangSpan did between the
agents on the way.

```mermaid
flowchart LR
    Git["Git history of --onto"] -->|"releases, landings"| API["GET /api/value"]
    Log["Coordinator event log"] -->|"refusals, notices"| API
    Files[".langspan/*.json"] -->|"targets, ranking"| API
    GH["gh, read-only, opt-in"] -.->|"CI runs, issues"| API
    API -->|"once a minute"| Page["Value view"]
```

*Figure 1. Each section of the Value view names its source. GitHub data is off
until you turn it on, so the dashed source sends nothing by default.*

![The Value view in the light theme at 1280 pixels wide, with the sections Value delivered, Delivery performance, Work mix, Backlog and Coordination, each with charts drawn from this repository's own history](../evidence/value-page/value-light-1280.png)

*Figure 2. The Value view of this repository on 29 November 2026, drawn from
its own Git history, GitHub data and coordinator log. No figure was made up;
the [Value page evidence](../evidence/value-page/README.md) records the run.*

## The five sections

| Section | Shows | Source |
| --- | --- | --- |
| Value delivered | Features and fixes the last 24 hours' releases delivered, and work landed but not yet released, with how long the oldest has waited | Git history of `--onto` |
| Delivery performance | Deployment frequency, lead time from landing to release, change failure rate and time to restore, each with its band, over 7 days | Git history, and GitHub CI runs when on |
| Work mix | Landings by kind (features, bugs, enablers) against the target in `.langspan/work-mix.json` | Git history |
| Backlog | Open issues by type, and the ten the repository ranks highest by WSJF in `.langspan/wsjf.json` | GitHub, when on |
| Coordination | Refused writes and how many the same session later completed, and interface notices | Coordinator event log |

A section whose source can't be read says why, with **Read it again**, and the
other sections still answer. While GitHub data is off, its figures keep their
place with a dash and a **Connect GitHub** link.

## Choose the history it reads

The figures read the history of `--onto`, by default `origin/HEAD`, in the
repository at `--root`, by default the current directory:

```sh
langspan dashboard --open --root . --onto origin/main
```

## What leaves your machine

Without GitHub data, nothing leaves your machine: the page reads Git and the
coordinator on loopback. To turn on GitHub data for one repository, run:

```sh
git config langspan.dashboardGithub true
```

The dashboard then runs your signed-in `gh` with read-only `GET` calls only.
`gh` keeps your sign-in; LangSpan never reads, stores or prints a credential.
Issue titles, bodies and logins are never kept or served.

## Limits

- The figures count what Git and GitHub record. They don't show that a
  change helped its users.
- Kinds of work come from Conventional Commits types, fixed label names and
  fixed title words, so a mislabeled change is counted by its label.
- The screenshot above is one repository on one day. It is a picture of the
  page, not evidence that LangSpan improved delivery.

[ADR 0045](../adr/0045-dashboard-value-view.md) records the decision, and
[the live dashboard](../usage/the-live-dashboard.md#github-data) documents
`/api/value` field by field.
