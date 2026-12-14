# Set up in one command

**For:** developers who want many agents to work in one checkout of a
repository without overwriting each other.
**Covers:** what `langspan setup` changes, its options and output, and the
demo that shows a refusal without an agent.
**Before you start:** install `langspan` from a
[release](install-a-release.md#install-a-release) or a
[source build](build-from-source.md#build-from-source). Close Claude Code
first, as for [`install --apply`](connect-a-native-agent.md#all-repositories-for-this-user).

LangSpan's default is many agents in one checkout of a repository
([ADR 0046](../adr/0046-shared-checkout-by-default.md)). Its hooks refuse
overlapping edits there, and each agent commits only its own lines with
`langspan commit --mine`
([commits in a shared checkout](commits-in-a-shared-checkout.md)).

In a terminal, `langspan` without arguments opens the keyboard-driven guide
described below on a computer where no agent is set up yet;
`langspan setup --interactive` opens it at any time. In a terminal smaller
than 58 × 14 the guide asks typed questions instead. When input or output is
not a terminal, `langspan` prints its help. The guide opens with Ember, a
deep-red pixel ant. The dim antenna tips and the word **Resting** mean setup
has no run in progress. At 40 columns the word appears below Ember. Compact
and text-only headers also say **Resting**. Where the header has room, Ember
can blink once. Set `LANGSPAN_NO_ANIMATION=1` to keep Ember still. Monochrome
terminals also show a still pose.

At **Review changes**, enter `f` to see individual file paths, then approve
or decline.

### Use the keyboard-driven guide

Run `langspan` in a terminal on a computer with no agent set up, or
`langspan setup --interactive` at any time. The guide
has three numbered steps. Use the arrow keys and Space to choose agents, then
review the changes before applying them. The connection step lists three
states, one per line: settings **Saved**, startup hook **Observed** and MCP
briefing **Verified**, and numbers what to do next in the agent. You can reopen the guide from the same checkout to check
again. When `langspan` started the guide, it opens the terminal dashboard
once setup finishes. When `langspan setup --interactive` started it, choose
**Open LangSpan**. A terminal too small for the guide gets a plain one that
asks instead.

## Run setup

```sh
langspan setup
```

```mermaid
flowchart LR
    Setup["langspan setup"] -->|"prints"| Plan["One plan"]
    Plan -->|"asks Set this up? [Y/n]"| You["You"]
    You -->|"yes, or --yes"| Install["langspan install --skill<br/>for each host"]
    Install -->|"then"| Svc["Login service<br/>starts the coordinator"]
    Svc -->|"then"| Doctor["langspan doctor"]
    You -->|"no terminal and no --yes"| Stop["Nothing changes"]
```

*Figure 1. Setup prints one plan and asks once; only after a yes does it
install the hooks, start the coordinator's login service and run
`langspan doctor`.*

The plan is about a screen long:

| Item | Detail |
| --- | --- |
| State directory | The directory every hook, CLI and MCP client uses. |
| Host files | For each selected host, one line per file `langspan install --skill` changes: user-level hooks, the MCP entry and the [LangSpan skill](connect-a-native-agent.md#the-langspan-skill). |
| Login service on macOS | A LaunchAgent, `~/Library/LaunchAgents/dev.langspan.coordinator.plist`. |
| Login service on Linux | A `systemd --user` unit, `~/.config/systemd/user/langspan.service` (under `XDG_CONFIG_HOME` when set). |

If setup cannot detect a supported host, it explains how to select one with
`--hosts`. For example, use `langspan setup --hosts antigravity` for a
custom Antigravity installation.

To configure landing separately later, run `langspan setup repository`
in your Git checkout. It shows the remote's cached default branch and
any existing landing policy. If the project has no policy, you can
choose an integration branch and gate, review the settings, and create
`.langspan/land.json`. Commit the file on the integration branch to use it.

## What setup installs

After a yes, setup applies the install and starts the login service. The
coordinator then runs at every login and restarts after a failure. Setup
ends by running `langspan doctor`.

On Claude Code, setup also installs task skills for landing, recovery and
shared commits. The landing skill covers the build budget. The shared-commit
skill explains how to capture verified lessons. On any host, run
`langspan --help` for the commands.

The service runs `langspan daemon --state-dir DIR` and appends its output to
`daemon.log` in the state directory. On Linux without a user manager, setup
installs no service, says so, and starts the coordinator in the background
instead. `langspan uninstall --apply` stops and removes the service with
everything else.

## Options

| Option | Effect |
| --- | --- |
| `--verbose` | Also shows each file's full text; the skill's text is shown once, however many hosts get a copy. |
| `--yes` | Applies the plan without asking, for scripts. |
| `--hosts` | As for `install`: names the hosts to set up. |
| `--home` | As for `install`; with `--home`, setup installs no login service. |
| `--state-dir` | As for `install`: the state directory to use. |
| `--json` | Errors as one JSON line on stderr. |

## Output

| Case | Output |
| --- | --- |
| No terminal and no `--yes` | The plan; nothing changes. |
| A second run | `Already set up; nothing to change.` |
| No workspace yet | Normal right after setup; `doctor` reports it as `ok`. The first hook of an agent session in a Git repository registers one. |
| A failure on a terminal | `langspan: ` and what failed and what to do. |
| A failure otherwise, or with `--json` | One JSON line on stderr, `{"level":"error","message":...}`. |

Setup ends on two lines. The first, how to work, is also the line
`langspan install --apply` ends on; the second is the next step:

```text
Run your agents in one checkout: LangSpan refuses their overlapping edits, and each commits only its own lines with `langspan commit --mine`. A worktree per agent works too; LangSpan then briefs each about the others' work.
Watch agent activity: run langspan in a terminal.
```

To give each agent its own worktree instead, see
[when to use worktrees](../adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead).

## See a refusal without an agent

To see LangSpan refuse an overlapping edit before you open an agent, run:

```sh
langspan demo
```

The demo needs no agent CLI or sign-in, and it takes no options. It makes a
temporary directory with a home, a state directory and a small workspace of
its own, and starts a coordinator there. It then sends that coordinator two
example Claude Code sessions, `alice` and `bob`, through the same hook code
an installed hook runs.

```mermaid
sequenceDiagram
    participant A as alice
    participant C as Demo coordinator
    participant B as bob
    A->>C: edits src/session.rs
    C-->>A: admitted, holds the file
    B->>C: edits the same function
    C-->>B: refused, with the reason
    A->>C: edit written
    C-->>A: hold ends
    B->>C: reads alice's change, edits again
    C-->>B: admitted
```

*Figure 2. In `langspan demo`, `bob`'s overlapping edit is refused while
`alice` holds the file, and admitted once `bob` has read her change.*

| Step | What happens |
| --- | --- |
| 1 | `alice` edits `src/session.rs` and holds the file. |
| 2 | `bob` edits the same function. The hook refuses the edit and prints the exact reason that `bob`'s agent would receive. |
| 3 | `alice`'s edit is written, and the hold ends. |
| 4 | `bob` reads the file with `alice`'s change and edits it again. The hook admits that edit. |

The demo then stops its coordinator and removes the temporary directory. It
doesn't connect to your coordinator, read your state directory or host
settings, or touch your repositories: its coordinator gets the temporary home
as `HOME`. On Unix, killing the demo also stops the coordinator and any
helpers in its process group. After an interruption, remove the temporary
directory named on the demo's second line if it still exists.

An install script and a Homebrew formula that run `langspan setup` for you
are not published yet ([ADR 0040](../adr/0040-one-command-setup.md)).

## Check that it worked

Run `langspan doctor` (setup runs it once already). Right after setup, the
missing workspace is reported as `ok`; the first agent session in a Git
repository registers one.

## Next steps

- [Connect a native agent](connect-a-native-agent.md)
- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
- [Configuration and limits](configuration-and-limits.md)
