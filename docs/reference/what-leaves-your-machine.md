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
    Local -.->|"remote enable"| Remote["Your Git remote"]
    Cmd["land, ship, promote"] -->|"commands you run"| Remote
    Dash["dashboard"] -.->|"GitHub data on"| GH["GitHub API via gh"]
```

*Figure 1. Data leaves only through your own Git remote or your own `gh`, and
only after you turn a feature on or run a command for that purpose. Dashed
paths are off by default.*

## Every outbound path

| Path | Off until | Trigger | What is sent | Where | See it or stop it |
| --- | --- | --- | --- | --- | --- |
| Work sharing | `langspan remote enable WORKSPACE --name NAME`, an owner grant: it refuses with `owner_grant_off` until `"owner_grants": true` is set in the state directory's `config.json` | In the background, while sharing is on | Your participant name and ID, session ID prefixes, host kinds, branches, and current and recent file paths. Never source contents. | A ref on your Git remote, `refs/langspan/peers/ID` (or the branch `langspan/peers/ID` with `--publish-as-branch`) | `remote outbox` shows the next payload; `remote sent` lists each one sent; `remote disable` stops and removes the ref |
| Task lines | `--share-task on` with `remote enable` | Each publication | The first line of each session's prompt | The same ref | Enable again without `--share-task on` |
| Messages to other machines | `--share-messages on` with `remote enable` | A message sent with `--remote on` | The message text, its sender and its paths | The same ref | Send without `--remote on`; enable again without `--share-messages on` |
| Landing and shipping | Never automatic | `langspan land`, `ship`, `catch-up`, `integrate check` | Git fetches and pushes of your commits, without force | Your Git remote, with Git's own sign-in | Don't run the command; `land` is a dry run without `--apply` in its `--onto` form |
| Promotion | Never automatic | `langspan promote` | Opens or updates one pull request: title, and a body listing the landed commits' IDs and subjects; `--merge` asks GitHub to merge | GitHub, through your signed-in `gh` | `promote --dry-run` prints the title and body and sends nothing |
| Issue closing | A `close_issue` command in `.langspan/land.json` | After a landing pushes | Whatever that command sends, such as `gh issue close` | Wherever the command goes | Remove `close_issue` |
| Dashboard GitHub data | `git config langspan.dashboardGithub true` | While the Value view is open, at most every 10 minutes | Read-only `gh api --method GET` requests for CI runs, issues and pull requests | GitHub, through your `gh` | `git config --unset langspan.dashboardGithub` |
| Dashboard listener | Never off loopback without `--allow-network` | `langspan dashboard` | The read-only page and its API, to whoever holds the URL's token | `127.0.0.1` unless you pass `--allow-network` | Stop the command |
| Automatic checks | `langspan check auto WORKSPACE --name NAME -- COMMAND` | After a session's batch of writes | Whatever your command sends | Wherever your command goes | `check auto WORKSPACE --off` |

The `langspan` binary makes no network request of its own: it reaches the
network only by running `git` or `gh`, as the table shows. It never checks
for updates. The install script downloads the release and its `SHA256SUMS`
from GitHub Releases when you run it.

## A publication, exactly

`langspan remote outbox` prints everything the next publication would send.
From a run of a trunk build of 0.16.2, right after sharing was turned on, with
no live session in the workspace:

```text
Not yet published. This is everything that leaves the machine for this workspace:
{
  "participant": "abf0178e8957600221808ddb6bd22bc0",
  "name": "Alice",
  "sequence": 1,
  "work": []
}
```

Each live session adds one entry to `work`, with its ID prefix, host kind,
branch and file paths. Everyone who can fetch the repository can read the
ref, so don't turn sharing on for a public repository.

## What never leaves

- Source contents, diffs and file versions.
- Credentials. LangSpan never reads, stores or forwards an agent host's,
  Git's or `gh`'s sign-in, or an API key; each tool keeps its own.
- Notes, standing decisions and the event log.
- Messages, unless you send one with `--remote on` while `--share-messages on`
  is set.

## Related

- [Share context through a Git remote](../usage/share-context-through-a-git-remote.md):
  every sharing option.
- [Security model](../security/threat-model.md): trust boundaries and threats
  for each path.
- [The Value view](../concepts/value-view.md): the dashboard's GitHub data.
