# What leaves your machine

**For:** anyone who needs to know what LangSpan sends over the network, and
when.
**Covers:** every path by which data leaves your machine, what triggers it,
what is sent, and how to stop it.

LangSpan has no telemetry and no account. The coordinator, its SQLite state
and the source index stay in your state directory, and the coordinator
answers only your user, on an owner-only Unix socket.

## Every outbound path

Only landing works in the background, and only after your yes to
`langspan setup`. It pushes nothing in a repository until you agreed there to
the address, the branch and the check
([how you are asked](../usage/checks-and-landing.md#your-yes-once-per-repository)).

| Path | Trigger | What is sent | Where | Stop it |
| --- | --- | --- | --- | --- |
| Landing by itself | An agent's finished commit, in a repository where landing is on | Git fetches the main branch. After your yes there it also pushes the commits that passed the check, without force | Your Git remote, with Git's own sign-in; pushes go only to the address you agreed to | `langspan line off` in the repository, or `langspan line off everywhere` |
| Landing by hand | `langspan land` or `catch-up` | Git fetches; `land` also pushes the commits you named, after the same yes | The same remote | Don't run the command |

The `langspan` binary makes no network request of its own: it reaches the
network only by running `git`, `gh` or a command you configured. It never
checks for updates. The install script downloads the release and its
`SHA256SUMS` from GitHub Releases when you run it.

## What LangSpan never sends

- Source contents, diffs and file versions, other than the commits you land
  or ship.
- Credentials. LangSpan never reads, stores or forwards an agent host's,
  Git's or `gh`'s sign-in, or an API key; each tool keeps its own.
- The event log.

## What your agents pass on

LangSpan shows agents in one project a short line of each other's prompts,
file names, function signatures, notes and messages. Each agent sends what it
sees to its own AI provider. So a line you typed in Claude Code can reach
OpenAI if a Codex agent works in the same project. To keep the prompt line
out, run `langspan install --prompt-summary off --apply`.

Your agent's provider has its own data handling.

## Related

- [Security model](../security/threat-model.md): trust boundaries and threats
  for each path.
