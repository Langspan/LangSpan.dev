# What leaves your machine

**For:** anyone who needs to know what LangSpan sends over the network, and
when.
**Covers:** every path by which data leaves your machine, what triggers it,
what is sent, and how to stop it.

LangSpan has no telemetry and no account. The coordinator, its SQLite state
and the source index stay in your state directory, and the coordinator
answers only your user, on an owner-only Unix socket.

## Every outbound path

Nothing leaves in the background, except through an automatic check you set
up yourself.

| Path | Trigger | What is sent | Where | Stop it |
| --- | --- | --- | --- | --- |
| Landing and shipping | `langspan land`, `ship`, `catch-up` or `integrate check` | Git fetches and pushes of your commits, without force | Your Git remote, with Git's own sign-in | Don't run the command. `land --onto` is a dry run without `--apply` |
| Pull requests | `langspan ship --pr` | The branch, title and body you give | GitHub, through your `gh` | Leave out `--pr` |
| Issue closing | A `close_issue` command in `.langspan/land.json`, after a landing pushes | Whatever that command sends, such as `gh issue close` | Wherever the command goes | Remove `close_issue` |
| Automatic checks | `langspan check auto WORKSPACE --name NAME -- COMMAND`, then a session's writes | Whatever your command sends | Wherever your command goes | `langspan check auto WORKSPACE --off` |

The `langspan` binary makes no network request of its own: it reaches the
network only by running `git`, `gh` or a command you configured. It never
checks for updates. The install script downloads the release and its
`SHA256SUMS` from GitHub Releases when you run it.

## What never leaves

- Source contents, diffs and file versions, other than the commits you land
  or ship.
- Credentials. LangSpan never reads, stores or forwards an agent host's,
  Git's or `gh`'s sign-in, or an API key; each tool keeps its own.
- Notes, standing decisions, messages and the event log.

Your agent's provider has its own data handling.

## Related

- [Security model](../security/threat-model.md): trust boundaries and threats
  for each path.
