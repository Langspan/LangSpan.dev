# What leaves your machine

**For:** anyone who needs to know what LangSpan sends over the network, and
when.
**Covers:** every path by which data leaves your machine, what triggers it,
what is sent, and how to see or stop it.
**Before you start:** nothing. LangSpan has no telemetry and no account.

With the defaults, LangSpan sends nothing. The coordinator, its SQLite state
and the source index stay in your state directory, and the coordinator
answers only your user, on an owner-only Unix socket.

```mermaid
flowchart LR
    Local["Coordinator and state"] -->|"default: nothing"| None["No network"]
    Cmd["land, ship"] -->|"commands you run"| Remote["Your Git remote"]
```

*Figure 1. Data leaves only through your own Git remote or your own `gh`, and
only after you turn a feature on or run a command for that purpose.*

## Every outbound path

| Path | Off until | Trigger | What is sent | Where | See it or stop it |
| --- | --- | --- | --- | --- | --- |
| Landing and shipping | Never automatic | `langspan land`, `ship`, `catch-up`, `integrate check` | Git fetches and pushes of your commits, without force | Your Git remote, with Git's own sign-in | Don't run the command; `land` is a dry run without `--apply` in its `--onto` form |
| Issue closing | A `close_issue` command in `.langspan/land.json` | After a landing pushes | Whatever that command sends, such as `gh issue close` | Wherever the command goes | Remove `close_issue` |
| Automatic checks | `langspan check auto WORKSPACE --name NAME -- COMMAND` | After a session's batch of writes | Whatever your command sends | Wherever your command goes | `check auto WORKSPACE --off` |

The `langspan` binary makes no network request of its own: it reaches the
network only by running `git` or `gh`, as the table shows. It never checks
for updates. The install script downloads the release and its `SHA256SUMS`
from GitHub Releases when you run it.

## What never leaves

- Source contents, diffs and file versions.
- Credentials. LangSpan never reads, stores or forwards an agent host's,
  Git's or `gh`'s sign-in, or an API key; each tool keeps its own.
- Notes, standing decisions, messages and the event log.

## Related

- [Security model](../security/threat-model.md): trust boundaries and threats
  for each path.
