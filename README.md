<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**The shipping layer for AI coding agents.**

LangSpan gives developers a terminal user interface (TUI) to run coding agents together in one checkout. Start Claude Code and Codex in their own panes, see which agent needs you, and follow their changes through checks and landing. Keep your existing agents, Git, CI, and code review.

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

You need macOS or Linux, Git, and an installed agent. From the Git checkout where your agents will work, run the installer. It opens setup in an interactive terminal.

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

You can also install and open LangSpan with Homebrew:

```shell
brew install langspan/tap/langspan && langspan
```

Or install it with npm (Node.js 18 or later):

```shell
npm install -g langspan && langspan
```

On first use, `langspan` opens setup. After an agent is configured, it opens the TUI. To reopen setup:

```shell
langspan setup --interactive
```

In **Choose agents**, use Space to select hosts and Enter to continue. Review the proposed changes, then follow the connection steps. For Codex, enable `features.hooks` and review the LangSpan hooks with `/hooks`. Choose **Open LangSpan** when explicit setup finishes.

The [install guide](docs/install.md) covers the install script, verified archives, platform requirements, and removal.

Check that everything is connected:

```shell
langspan doctor
```

Each line starts with `ok` or `FIX`, and a `FIX` line names the command that fixes it. On a new install, `doctor` reports that no workspace is registered yet; your first agent session registers one.

## Start a swarm

A **swarm** is a group of agents working on one task. The **lead** plans and delegates the work. Install `tmux` 3.2 or later and configure Claude Code or Codex before starting.

1. Run `langspan` in your checkout. Select **Start a swarm** or press `n`.
2. Choose a lead and up to three other agents. Use left and right arrows to change the number of agents, up and down to select a role, and Space to choose Claude Code or Codex for that role.
3. Press Enter. LangSpan opens each agent's own interface in a `tmux` pane, with a control pane above them on wider terminals.
4. Give the lead your task in its pane. Each agent keeps its host's permission prompts. LangSpan coordinates edits, messages, and the shared task ledger.

Agents you start separately remain coordinated. See [starting a swarm](docs/usage/start-a-swarm.md) for host setup, terminal layouts, and recovery.

## Follow the work in the terminal

The TUI shows active agents, held edits, messages, checks, and delivery status. The **Swarm** view shows members and their tasks. **Lanes** shows each session's recent activity. **Value** shows recorded delivery figures.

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

In a benchmark where only the change itself shows its new form, the combined build passed before repair in 5 of 5 trials with LangSpan, at 2 sessions and again at 5. Each LangSpan session worked in its own worktree of one repository, and LangSpan told it when another session changed how a function is called. That notice made the difference; LangSpan held or refused no write. With each session in a separate clone, the build passed in 0 of 5, and also in 0 of 5 when each session was given its peers' task descriptions.

```mermaid
flowchart LR
    W["Separate clones"] -->|"merge late"| WF["0 of 5 pass"]
    T["Clones with peers' tasks"] -->|"merge late"| TF["0 of 5 pass"]
    L["LangSpan, worktrees"] -->|"told of the changed call"| LP["5 of 5 pass"]
```

*Figure 1. The combined build before repair, at each of 2 and 5 sessions. The LangSpan arm used worktrees of one repository, not one shared checkout. LangSpan used 1.25 to 1.54 times the tokens of clones with task descriptions, and 1.28 to 1.43 times those of separate clones. Claude Code, one Mac, 30 trials: [evidence](docs/evidence/k1-private-decision/README.md).*

One shared checkout, LangSpan's default, shows no such gain yet, because there every session already edits the same files. On the same task, at 10 sessions the combined build passed before repair in 5 of 5 with LangSpan and in 5 of 5 without it, and LangSpan used 1.79 times the tokens per accepted task, repair included ([evidence](docs/evidence/k1-shared-checkout-n10/README.md)).

<!-- end generated -->

<a id="coordinate-changes-through-landing"></a>

## How it works

- **Checks on the combined code.** `langspan land` tests the actual integration tree using your repository's gate. It pushes only after the check passes; a red branch blocks ordinary landings.
- **Protection against conflicting edits.** Supported hooks hold a stale or overlapping write and tell the agent what to reread.
- **Notices about dependent code.** A local source index alerts related sessions when function signatures, names or references change. It matches names, not resolved types.
- **Session-owned commits.** `langspan commit --mine` commits only the lines attributable to that session.
- **Promotion toward release.** `langspan promote` can prepare a tested snapshot for the default branch, subject to your GitHub checks and review rules. LangSpan can trace changes to tagged releases; your deployment system handles production.
- **Briefings and messages.** Agents learn about related uncommitted work, and `langspan message --to-path` or `--to-symbol` delivers relevant handoffs.

The terminal interface, hooks, CLI, and MCP tools use the same local coordinator. [How LangSpan works](docs/concepts/how-langspan-works.md) follows one edit through it.

## Hosts

<a id="supported-agents"></a>

The swarm launcher starts Claude Code and Codex. Setup also connects Cursor and Antigravity for sessions you open yourself. Hermes is installed only when named.

| Host | Status |
| --- | --- |
| Claude Code | Verified on a real host |
| Codex | Verified on a real host (codex-cli 0.171.0) |
| Antigravity | Verified on a real host (Antigravity CLI `agy` 1.5.14), with [two limits](docs/usage/connect-a-native-agent.md#antigravity) |
| Cursor | CLI verified on cursor-agent 2026.12.01-2cce722; the editor is not yet verified |
| Hermes agent | Checked against a real run of Hermes v0.23.5; installed only when named |

Each host has a page: [Claude Code](docs/hosts/claude-code.md), [Codex](docs/hosts/codex.md), [Cursor](docs/hosts/cursor.md), [Antigravity](docs/hosts/antigravity.md) and [Hermes](docs/hosts/hermes.md). [Host evidence](docs/reference-overview.md#current-availability) lists what each run covered.

<a id="limits"></a>

## Limits

LangSpan runs locally and requires no LangSpan account. [Sharing through a Git remote](docs/usage/share-context-through-a-git-remote.md) is opt-in. Your coding agent's provider has its own data handling.

Coordination covers edits that go through the hooks; a write outside them can bypass it. Every benchmark run so far used Claude Code on one Mac, and none had 16 or more agents. In one checkout, one agent's unfinished edit can break another's build. [Limits and what isn't verified](docs/concepts/limits.md) lists the rest.

One checkout is the default ([ADR 0046](docs/adr/0046-shared-checkout-by-default.md)). To give each agent its own worktree instead, see [when to use worktrees](docs/adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead).

## Documentation

- [Documentation index](docs/README.md): every page, by what you want to do
- [Quickstart](docs/quickstart.md): two coordinated agents in one checkout; try the optional example with `langspan demo`
- [Install and verify](docs/install.md): Homebrew, npm, the script, the Claude Code plugin, by hand, and removal
- [Concepts](docs/concepts/how-langspan-works.md): the shared checkout, landing and message delivery
- [Common tasks](docs/common-tasks.md) and [troubleshooting](docs/troubleshooting.md)
- [Command reference](docs/reference/cli.md) and [MCP tools](docs/usage/mcp.md): every command and tool
- [What leaves your machine](docs/reference/what-leaves-your-machine.md), the [security model](docs/security/threat-model.md) and the [coordination benchmark](benchmarks/coordination/README.md)

## Contributing

[![Rust (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&color=3F3E44&logo=rust)](https://github.com/Langspan/LangSpan.dev/blob/main/rust-toolchain.toml) [![MCP SDK (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rmcp.version&label=MCP%20SDK&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![rusqlite (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rusqlite.version&label=rusqlite&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![Tree-sitter (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Fcrates%2Flangspan-graph%2FCargo.toml&query=%24.dependencies%5B%22tree-sitter%22%5D&label=Tree-sitter&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/crates/langspan-graph/Cargo.toml) [![Tokio (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.tokio.version&label=Tokio&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml)

<sub>Dependency badges track the pins on main.</sub>

[Contributing](CONTRIBUTING.md) · [Engineering guide](docs/engineering.md) · [Agent context](AGENTS.md) · [Security](SECURITY.md) · [Apache-2.0](LICENSE)
