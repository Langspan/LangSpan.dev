<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**The shipping layer for AI coding agents.**

LangSpan helps developers take a task from parallel edits in one checkout to a combined change ready for review. Give a lead agent the task. LangSpan tells agents when a peer changes code they use, shows you which pane needs a decision, and checks their work together before it lands. You keep your agents, Git, CI, and release process.

**Recorded terminal output** · [Two Claude Code sessions on macOS](docs/evidence/swarm-claude-code/README.md)

```text
⚑ claude-2 is waiting on you: permission prompt  w goes there
```

[![Latest stable release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![Rust checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![Core license](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/LICENSE) [![Supported release platforms: macOS and Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/#start) [![Project website](https://img.shields.io/badge/website-langspan.dev-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/)

<a id="get-started"></a>
<a id="verify-the-binary"></a>
<a id="verify-a-download"></a>
<a id="build-from-source"></a>
<a id="connect-a-native-agent"></a>
<a id="one-project"></a>

## Quickstart

For a first swarm, you need macOS or Linux, Git, `tmux` 3.2 or later, and Claude Code, Codex or the Antigravity CLI (`agy`). Start your agent once and sign in. From the Git checkout where the agents will work, install LangSpan. The installer opens setup in an interactive terminal.

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

If setup didn't open, follow any PATH instructions the installer printed, then run:

```shell
langspan setup --interactive
```

In **Choose agents**, use Space to select your host and Enter to review its hooks and configuration. Apply the changes. For Codex, enable `features.hooks` and trust the LangSpan hooks in `/hooks` from this checkout. Choose **Open LangSpan** when setup finishes.

In a terminal, `langspan` opens the setup guide on a computer with no agent set up and the terminal interface once one is; without a terminal, it prints the command help. Release builds cover macOS on Apple silicon and Intel, and Linux on ARM64 and x86-64 with glibc 2.35 or later. Other ways to install, including Homebrew and npm, are in the [install guide](docs/install.md).

## Start a swarm

A **swarm** is a group of agents working on one task. The **lead** plans and delegates the work.
Hooks refuse a lead's edits to files the repository keeps and name a worker to hand them to. A Claude Code lead also starts without built-in edit, write or subagent tools; the effect on MCP tools is unverified.

1. In LangSpan, press `n` for **Start a swarm**. To return here later, run `langspan` in your checkout.
2. Start with a lead and one member. Use up and down to select each role and Space to pick the host you configured. Press Enter to open their panes.
3. Give the lead a task with a check you can review. For example, “Fix the failing parser test. Ask the other agent to check the callers, then run the parser suite and show me the result.” In the control pane, watch who claimed each task. Press `w` when an agent needs your input.
4. To land the result, ask the lead to have each agent commit its own lines with `langspan commit --mine` and run `langspan land`. It pushes only if the check your landing policy names passes; `langspan setup repository` creates that policy.

The launcher supports a lead and up to three other agents. While the control pane is open, the lead can ask for another Claude Code member with `langspan swarm add`. If setup needs attention, `langspan doctor` names the fix. See [starting a swarm](docs/usage/start-a-swarm.md) for layouts and recovery.

## Follow the work in the terminal

The terminal user interface (TUI) shows active agents, held edits, messages, checks, and delivery status. The **Swarm** view shows members and their tasks. **Lanes** shows each session's recent activity. **Value** shows recorded delivery figures.

| Key | Action |
| --- | --- |
| `Tab` | Switch sections |
| `Enter` | Inspect an item; in Swarm, focus the selected agent |
| `w` | Focus the agent waiting for your input |
| `M` in Swarm | Compose a message to swarm members |
| `?` | Show keyboard help |
| `X`, then `y`, in Swarm | Stop the swarm and its agent panes |

Answer permission prompts in the agent's own pane. Closing the outer terminal detaches and leaves the swarm running. To return, run `langspan` and choose **Return to swarm**, or run `langspan swarm attach`.

The [terminal guide](docs/usage/the-live-dashboard.md#watch-from-a-terminal) covers the other views and controls. A [browser dashboard](docs/usage/the-live-dashboard.md) is also available with `langspan dashboard --open`.

## What we've measured

<!-- generated by scripts/gen-docs.py from docs/tables/readme-result.txt and docs/claims.json; edit those, not this text -->

On 29 November 2026, Claude Code agents on one Mac worked on a function whose new signature only the changing agent knew. At 2 sessions and again at 5, the combined build passed before repair in 5 of 5 trials with LangSpan. Each session had its own worktree. LangSpan sent the callers notices about the changed signature. LangSpan held no writes. With a separate clone per session, the build passed in 0 of 5, and in 0 of 5 when agents also had their peers' task descriptions.

```mermaid
flowchart LR
    W["Separate clones"] -->|"merge late"| WF["0 of 5 pass"]
    T["Clones with peers' tasks"] -->|"merge late"| TF["0 of 5 pass"]
    L["LangSpan, worktrees"] -->|"told of the changed call"| LP["5 of 5 pass"]
```

*Figure 1. On 29 November 2026, the study ran 30 trials at build `0c32b413`, five per setup at each session count. Including repairs, LangSpan used 1.25 to 1.54 times the total tokens of clones with peer task descriptions and 1.28 to 1.43 times those of plain clones. [Study and results](docs/evidence/k1-private-decision/README.md).*

On 30 November 2026, ten Claude Code sessions on one Mac worked on the same task in one shared checkout (build `7a7a57da`). Before repair, the combined build passed in 5 of 5 trials with LangSpan and 5 of 5 without it. LangSpan used 1.79 times the tokens per accepted task, including repairs. [Ten-session study and results](docs/evidence/k1-shared-checkout-n10/README.md).

<!-- end generated -->

<a id="coordinate-changes-through-landing"></a>

## How it works

- **Checks on the combined code.** Choose the command that must pass for your repository. Landing requires a passing check for the exact tree the agents' commits produce together. A change to that tree needs fresh evidence. [Checks and landing](docs/usage/checks-and-landing.md)
- **Protection against conflicting edits.** Supported hooks hold a stale or overlapping write and tell the agent what to reread.
- **Recovery after a host exits.** When LangSpan sees a session's host process alive and later detects its exit, it ends the session and releases its leases. A peer in the same checkout can run `langspan adopt SESSION` to take over its uncommitted lines, including after a headless run.
- **Notices about dependent code.** A local source index alerts related sessions when function signatures, names or references change. It matches names, not resolved types.
- **Session-owned commits and pull requests.** `langspan commit --mine` commits only the lines attributable to that session, and `langspan ship BRANCH COMMIT... --pr` pushes those commits to a pull-request branch and opens or updates its GitHub pull request without touching the shared checkout.
- **Promotion toward release.** `langspan promote` can prepare a tested snapshot for the default branch, subject to your GitHub checks and review rules. LangSpan can trace changes to tagged releases; your deployment system handles production.
- **Session-owned checks.** `langspan check --mine -- COMMAND...` checks those lines in a temporary tree.
- **Briefings and messages.** Agents learn about related uncommitted work, and `langspan message --to-path` or `--to-symbol` delivers relevant handoffs.
- **Reusable tools and task skills.** An agent can look up a checked example of a similar task to see which files changed and which helpers it used. Claude Code also gets task skills for landing, recovering after a restart, and committing its own lines without you relaying the steps. [Worked examples](docs/usage/checks-and-landing.md#worked-examples-from-finished-checked-tasks) · [Installed guidance](docs/usage/connect-a-native-agent.md#the-langspan-skill)

The terminal interface, hooks, CLI, and MCP tools use the same local coordinator. [How LangSpan works](docs/concepts/how-langspan-works.md) follows one edit through it.

## Headless commands

- `langspan statusline` shows a one-line summary for a shell prompt.
- `langspan status --json` adds `summary` counts.
- `langspan watch --ndjson` streams them. [Headless output](docs/usage/the-day-so-far.md#follow-state-changes)
- `langspan session list|show`, `claim`, `release`, `handoff` and `gate status` script sessions, leases and check receipts.

## Hosts

<a id="supported-agents"></a>

You can coordinate sessions you open yourself with any host in this table. The swarm picker starts Claude Code, Codex and Antigravity, plus Grok Build when `grok` is on `PATH` (no live Grok swarm run is verified yet), and warns when the host's version has no recorded evidence.

| Host | Coordination | Swarm picker |
| --- | --- | --- |
| [Claude Code](docs/hosts/claude-code.md) | Hooks and briefings. [Recorded swarm on macOS](docs/evidence/swarm-claude-code/README.md) | Lead or member; native swarm run on 2.1.337 |
| [Codex](docs/hosts/codex.md) | Requires enabled, trusted hooks. [Recorded swarm with Codex CLI 0.174.0](docs/evidence/swarm-host-codex/README.md) | Lead or member; native swarm run on 0.174.0 |
| [Antigravity](docs/hosts/antigravity.md) | CLI edits verified on `agy` 1.5.14, with [limits](docs/usage/connect-a-native-agent.md#antigravity) | Lead or member; join evidence on `agy` 1.5.25, where it joins at its first prompt |
| [Cursor](docs/hosts/cursor.md) | CLI hooks verified on cursor-agent 2026.12.01-2cce722. The editor still needs verification. | Not offered |
| [Hermes](docs/hosts/hermes.md) | Opt-in adapter checked on v0.23.5. The session-directory lookup has fixture coverage only. | Not offered |

A Codex member needs a sandbox that lets it reach LangSpan's socket; the picker warns when Codex's sandbox may block it. [Starting a swarm](docs/usage/start-a-swarm.md) covers each host's lead and member limits.

Grok Build gets native hooks without the between-steps watcher.

<a id="limits"></a>

## Limits

LangSpan runs locally and requires no LangSpan account. [Sharing through a Git remote](docs/usage/share-context-through-a-git-remote.md) is opt-in. Your coding agent's provider has its own data handling.

Coordination covers edits that go through the hooks. A write outside them can bypass it. The November 2026 checkout comparisons used Claude Code on one Mac with at most ten agents. In one checkout, one agent's unfinished edit can break another's build. [Limits and what isn't verified](docs/concepts/limits.md) lists the rest.

One checkout is the default ([ADR 0046](docs/adr/0046-shared-checkout-by-default.md)). To give each agent its own worktree instead, see [when to use worktrees](docs/adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead).

## Documentation

- [Documentation index](docs/README.md): every page, by what you want to do
- [Quickstart](docs/quickstart.md): a first swarm, from install to a landed change; try the optional example with `langspan demo`
- [Install and verify](docs/install.md): Homebrew, npm, the script, the Claude Code plugin, by hand, upgrades and removal
- [Concepts](docs/concepts/how-langspan-works.md): the shared checkout, landing and message delivery
- [Common tasks](docs/common-tasks.md) and [troubleshooting](docs/troubleshooting.md)
- [Command reference](docs/reference/cli.md) and [MCP tools](docs/usage/mcp.md): every command and tool
- [What leaves your machine](docs/reference/what-leaves-your-machine.md), the [security model](docs/security/threat-model.md) and the [coordination benchmark](benchmarks/coordination/README.md)

## Contributing

[![Rust (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&color=3F3E44&logo=rust)](https://github.com/Langspan/LangSpan.dev/blob/main/rust-toolchain.toml) [![MCP SDK (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rmcp.version&label=MCP%20SDK&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![rusqlite (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rusqlite.version&label=rusqlite&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![Tree-sitter (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Fcrates%2Flangspan-graph%2FCargo.toml&query=%24.dependencies%5B%22tree-sitter%22%5D&label=Tree-sitter&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/crates/langspan-graph/Cargo.toml) [![Tokio (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.tokio.version&label=Tokio&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml)

<sub>Dependency badges track the pins on main.</sub>

[Contributing](CONTRIBUTING.md) · [Engineering guide](docs/engineering.md) · [Agent context](AGENTS.md) · [Security](SECURITY.md) · [Apache-2.0](LICENSE)
