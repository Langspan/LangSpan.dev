<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**The shipping layer for AI coding agents.**

## Your agents write code faster. Get working software to customers sooner.

AI coding agents can finish their tasks without producing one working feature. LangSpan helps close that gap. It coordinates agents and subagents in one checkout, catches conflicting edits, keeps each session's changes attributable, and tests the combined code before it lands.

Keep Claude Code, Codex, Cursor, Antigravity, Git, and your existing CI. LangSpan sits between agent-generated changes and your delivery pipeline; it does **not** replace code review or deploy to production. [See how it works](https://langspan.dev/#how-it-works).

[![Latest stable release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![Rust checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![Core license](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/LICENSE) [![Supported release platforms: macOS and Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/#start) [![Project website](https://img.shields.io/badge/website-langspan.dev-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/)

<a id="get-started"></a>
<a id="verify-the-binary"></a>
<a id="verify-a-download"></a>
<a id="build-from-source"></a>
<a id="connect-a-native-agent"></a>
<a id="one-project"></a>

## Quickstart

You need macOS or Linux, Git, and Claude Code, Codex, Cursor or Antigravity. Install the latest release with Homebrew:

```shell
brew install langspan/tap/langspan && langspan
```

Or install it with npm (Node.js 18 or later):

```shell
npm install -g langspan && langspan
```

Without Homebrew or npm, use the install script. It checks the download against the release's `SHA256SUMS` and installs `langspan` in `~/.local/bin`, without root:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

The install script opens setup in an interactive terminal. Once an agent is set up, `langspan` opens the terminal interface instead. To open the guide again, run this from the checkout you want your agents to use.

```shell
langspan setup --interactive
```

To read the script first, or to install an archive from [GitHub releases](https://github.com/Langspan/LangSpan.dev/releases/latest) by hand and verify its checksum, see the [install guide](docs/install.md).

Select the agents you use, review the proposed files and coordinator setup, and approve the changes. Open fresh agent sessions in the same checkout. In Codex, review the hooks with `/hooks`.

In a Git checkout, the guide can also help configure where work lands. To revisit those choices, run `langspan setup repository`.

Check that everything is connected:

```shell
langspan doctor
```

Each line starts with `ok` or `FIX`, and a `FIX` line names the command that fixes it. On a new install, `doctor` reports that no workspace is registered yet; your first agent session registers one.

Run `langspan` in another terminal in that checkout to see the agents and their activity. Press `?` for help and `q` to return to the shell.

The [quickstart](docs/quickstart.md) walks you through working with two agents in one checkout. Its optional example also runs on its own with `langspan demo`, or with `npx langspan demo` before you install.

## The problem

**Three agents said “done.” Your customer is still waiting.** Generating code is not the same as delivering working software. The work still has to fit together, pass checks, and reach a release.

Two agents in one checkout both change `refresh()` in `src/session.rs`. If the second agent writes from the version it read before the first agent's change, it overwrites that change, and neither agent is told. Separate worktrees avoid the clash but defer it: each branch builds alone, and the combined build can fail at merge time.

LangSpan puts the other agent's work in front of the agent before it writes. The hook refuses the overlapping edit and names the session that holds the file:

**Recorded** · Codex session, 25 November 2026 · [Full text](https://github.com/Langspan/LangSpan.dev/blob/e35aed3/docs/evidence/codex-real-host/README.md#2-a-conflicting-edit)

```text
editing now: "src/gate.rs"
Command blocked by PreToolUse hook: LangSpan coordination conflict.
```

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

## How it works

One Rust executable runs the hooks, a local coordinator, the CLI and a stdio MCP server. No account or hosted service is needed, and nothing leaves your machine unless you turn on [sharing through a Git remote](docs/usage/share-context-through-a-git-remote.md).

```mermaid
flowchart LR
    Host["Agent host"] -->|"asks before a write"| Hook["Hooks"]
    Hook -->|"Unix socket"| Coord["Coordinator"]
    Coord -->|"appends events"| State[("SQLite")]
    Coord -->|"reads status and diffs"| Git["Git"]
    Coord -->|"briefing or refusal"| Hook
    Tools["Terminal UI, CLI, MCP, browser"] -->|"same operations"| Coord
```

*Figure 2. Every interface calls the same coordinator, which is the only writer of the state. [How LangSpan works](docs/concepts/how-langspan-works.md) follows one write through it.*

## What you get

- **Checks on the combined code.** `langspan land` tests the actual integration tree using your repository's gate. It pushes only after the check passes; a red branch blocks ordinary landings.
- **Protection against conflicting edits.** Supported hooks hold a stale or overlapping write and tell the agent what to reread.
- **Notices about dependent code.** A local source index alerts related sessions when function signatures, names or references change. It matches names, not resolved types.
- **Session-owned commits.** `langspan commit --mine` commits only the lines attributable to that session.
- **Promotion toward release.** `langspan promote` can prepare a tested snapshot for the default branch, subject to your GitHub checks and review rules. LangSpan can trace changes to tagged releases; your deployment system handles production.
- **Briefings and messages.** Agents learn about related uncommitted work, and `langspan message --to-path` or `--to-symbol` delivers relevant handoffs.
- **Visibility.** `langspan` shows agents, refused writes, the landing queue and delivery figures in your terminal. For the [browser dashboard](docs/usage/the-live-dashboard.md#open-the-dashboard), run `langspan dashboard --open`.

![The Live view from a real run of two Claude Code sessions in one checkout: a red Write held card with a Held wire to the other session's edit of src/session.rs.](docs/assets/dashboard/live/held-write.png)

*The browser dashboard, from a real run of two Claude Code sessions.*

## Hosts

<a id="supported-agents"></a>

Setup detects Claude Code, Codex, Cursor and Antigravity. It shows which agents already have LangSpan settings and offers to configure the others.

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

Coordination covers edits that go through the hooks; a write outside them can bypass it. Every benchmark run so far used Claude Code on one Mac, and none had 16 or more agents. In one checkout, one agent's unfinished edit can break another's build. [Limits and what isn't verified](docs/concepts/limits.md) lists the rest.

One checkout is the default ([ADR 0046](docs/adr/0046-shared-checkout-by-default.md)). To give each agent its own worktree instead, see [when to use worktrees](docs/adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead).

## Documentation

- [Documentation index](docs/README.md): every page, by what you want to do
- [Quickstart](docs/quickstart.md): five minutes from install to two coordinated agents
- [Install and verify](docs/install.md): Homebrew, npm, the script, the Claude Code plugin, by hand, and removal
- [Watch your agents](docs/usage/the-live-dashboard.md#watch-from-a-terminal): terminal controls and the browser dashboard
- [Concepts](docs/concepts/how-langspan-works.md): the shared checkout, landing and message delivery
- [Common tasks](docs/common-tasks.md) and [troubleshooting](docs/troubleshooting.md)
- [Command reference](docs/reference/cli.md) and [MCP tools](docs/usage/mcp.md): every command and tool
- [What leaves your machine](docs/reference/what-leaves-your-machine.md), the [security model](docs/security/threat-model.md) and the [coordination benchmark](benchmarks/coordination/README.md)

## Contributing

[![Rust (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&color=3F3E44&logo=rust)](https://github.com/Langspan/LangSpan.dev/blob/main/rust-toolchain.toml) [![MCP SDK (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rmcp.version&label=MCP%20SDK&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![rusqlite (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rusqlite.version&label=rusqlite&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![Tree-sitter (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Fcrates%2Flangspan-graph%2FCargo.toml&query=%24.dependencies%5B%22tree-sitter%22%5D&label=Tree-sitter&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/crates/langspan-graph/Cargo.toml) [![Tokio (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.tokio.version&label=Tokio&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml)

<sub>Dependency badges track the pins on main.</sub>

[Contributing](CONTRIBUTING.md) · [Engineering guide](docs/engineering.md) · [Agent context](AGENTS.md) · [Security](SECURITY.md) · [Apache-2.0](LICENSE)
