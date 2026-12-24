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

Bare `langspan` shows the same plan before setup and changes nothing. After
setup it prints a short status.

## Run setup

```sh
langspan setup
```

```mermaid
flowchart LR
    Setup["langspan setup"] -->|"prints"| Plan["One plan"]
    Plan -->|"asks Set this up? [Y/n]"| You["You"]
    You -->|"yes, or --yes"| Install["langspan install --skill<br/>for each host"]
    Install -->|"then"| Svc["Starts the coordinator"]
    Svc -->|"then"| Doctor["langspan doctor"]
    You -->|"no terminal and no --yes"| Stop["Nothing changes"]
```

*Figure 1. Setup prints one plan and asks once; only after a yes does it
install the hooks, start the coordinator and run `langspan doctor`.*

The plan is about a screen long:

| Item | Detail |
| --- | --- |
| State directory | The directory every hook, CLI and MCP client uses. |
| Host files | For each selected host, one line per file `langspan install --skill` changes: user-level hooks, the MCP entry and the [LangSpan skill](connect-a-native-agent.md#the-langspan-skill). |
| Landing | Agents work in folders of their own; what they commit goes into one line, is checked together and is pushed to the main branch when it passes. `langspan line off` turns it off in a repository. For Claude Code, `settings.json` also gets the folder they work in, under `permissions.additionalDirectories`. |

If setup cannot detect a supported host, it explains how to select one with
`--hosts`. For example, use `langspan setup --hosts antigravity` for a
custom Antigravity installation.

To set up landing separately, run `langspan setup repository` in your Git
checkout. It shows the remote, the release branch your Git host uses and any
landing policy. If the project has none, it prints the policy it would write
from what it found and the options you give, and asks once. Without a
terminal, as when an agent runs it, it changes nothing until you add `--yes`:

```sh
langspan setup repository --onto develop --check "make check"
langspan setup repository --onto develop --check "make check" --yes
```

`--yes` also registers the checkout as a workspace. `--remote` names another
remote. When landings would go to
the release branch, setup asks about that on its own first, and with `--yes`
you also add `--release-branch`. Commit
`.langspan/land.json` on the integration branch to use it. Landing needs a
remote and at least one commit; everything else works without them.

## What setup installs

After a yes, setup applies the install, turns on
[landing](checks-and-landing.md#landing-by-itself), starts the coordinator and
runs `langspan doctor`. When an agent runs setup, landing stays off until you
run `langspan setup` in a terminal of your own; an installation from before
landing was part of setup is told so once. Later a hook starts the coordinator when it finds none
([how it starts](start-the-coordinator.md)).

On Claude Code, setup also installs task skills for landing, recovery and
shared commits. On any host, `langspan --help` lists the commands.

`langspan uninstall --apply` stops the coordinator and removes everything
setup wrote.

## Options

| Option | Effect |
| --- | --- |
| `--verbose` | Also shows each file's full text; the skill's text is shown once, however many hosts get a copy. |
| `--yes` | Applies the plan without asking, for scripts. It does not approve Codex's hooks. |
| `--trust-codex-hooks SET` | Approves exactly the Codex hooks setup showed under that name. If they differ by then, it changes nothing, approves none and shows the new set. It fails when `codex` is not on `PATH`. |
| `--hosts` | As for `install`: names the hosts to set up. |
| `--statusline off` | Leaves out the status line. Setup never replaces one you already have. |
| `--home` | As for `install`. |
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

Setup ends with how to work, which is also the line
`langspan install --apply` ends on, then the next step in each tool:

```text
Run your agents in one checkout: LangSpan refuses their overlapping edits.
Next, Claude Code: start a new session in your repository.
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
as `HOME`. Killing the demo also stops the coordinator and any
helpers in its process group. After an interruption, remove the temporary
directory named on the demo's second line if it still exists.

## Check that it worked

Run `langspan doctor` (setup runs it once already). Right after setup, the
missing workspace is reported as `ok`; the first agent session in a Git
repository registers one.

## Next steps

- [Connect a native agent](connect-a-native-agent.md)
- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
- [Configuration and limits](configuration-and-limits.md)
