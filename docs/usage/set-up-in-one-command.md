# Set up in one command

**For:** developers who want many agents to work in one checkout of a
repository without overwriting each other.
**Covers:** what `langspan setup` changes, its options and output.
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
setup it shows [who is at work](the-live-dashboard.md).

## Run setup

```sh
langspan setup
```

```mermaid
flowchart LR
    Setup["langspan setup"] -->|"prints"| Plan["One plan"]
    Plan -->|"asks Set this up? [Y/n]"| You["You"]
    You -->|"yes, or --yes"| Install["langspan install<br/>for each host"]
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
| Host files | For each selected host, one line per file `langspan install` changes: user-level hooks, the MCP entry and the [LangSpan skill](connect-a-native-agent.md#the-langspan-skill). |
| Landing | Agents work in folders of their own. Their commits wait in one line. `langspan line off` stops automatic checks and pushes. Bring waiting commits into your checkout with `langspan line land`. For Claude Code, `settings.json` also gets the folder they work in, under `permissions.additionalDirectories`, and for Codex `config.toml` gets it under `sandbox_workspace_write.writable_roots`. Uninstall takes both out again. In a repository that names its check, the plan also asks for [your yes to the first check and push](checks-and-landing.md#your-yes-once-per-repository) there. |

If setup cannot detect a supported host, it explains how to select one with
`--hosts`. For example, use `langspan setup --hosts antigravity` for a
custom Antigravity installation.

Landing needs a remote, at least one commit and a check. If the project names no
check yet, the agent asks you which command it is and
[writes it down](checks-and-landing.md#landing-by-itself). Everything else works
without them.

## What setup installs

After a yes, setup applies the install, turns on
[landing](checks-and-landing.md#landing-by-itself), starts the coordinator and
runs `langspan doctor`. Only an answer you type agrees to landing. After
`--yes`, or when an agent runs setup, landing stays off until you run
`langspan setup` in a terminal of your own; an installation from before landing
was part of setup is told so once. Later a hook starts the coordinator when it finds none
([how it starts](start-the-coordinator.md)).

On Claude Code, setup also installs task skills for landing, recovery and
shared commits. On any host, `langspan --help` lists the commands.

`langspan uninstall --apply` stops the coordinator and removes everything
setup wrote.

## Options

| Option | Effect |
| --- | --- |
| `--verbose` | Also shows each file's full text; the skill's text is shown once, however many hosts get a copy. |
| `--yes` | Applies the plan without asking, for scripts. It does not approve Codex's hooks, and landing stays unanswered. |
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
| No workspace yet | Normal right after setup. The first hook of an agent session in a Git repository registers one. |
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

## Check that it worked

Run `langspan doctor` (setup runs it once already). It ends
with `Nothing needs attention.`; the first agent session in a Git repository
registers its workspace.

## Next steps

- [Connect a native agent](connect-a-native-agent.md)
- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
- [Configuration and limits](configuration-and-limits.md)
