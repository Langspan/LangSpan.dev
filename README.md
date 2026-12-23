<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**Put several coding agents on one feature. Get one working change.**

[![Latest release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![npm](https://img.shields.io/npm/v/langspan?style=flat-square&labelColor=151513&color=3F3E44)](https://www.npmjs.com/package/langspan) [![Checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![License: Apache-2.0](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](LICENSE) [![macOS | Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-3F3E44?style=flat-square&labelColor=151513)](docs/install.md) [![Discussions](https://img.shields.io/badge/discussions-ask%20a%20question-3F3E44?style=flat-square&labelColor=151513)](https://github.com/Langspan/LangSpan.dev/discussions)

Tools that give each agent its own worktree avoid conflicts until the merge, where they break your build. LangSpan settles them while Claude Code, Codex, Grok Build and Antigravity are still editing the same checkout.

<img alt="LangSpan shows a held edit, explains why the agent is waiting, and lands the combined change" src="docs/assets/recordings/story.gif" width="640">

*Agents share one checkout. One waits for a file another is editing, then the combined change lands on main.*

<a id="get-started"></a>
<a id="verify-the-binary"></a>
<a id="verify-a-download"></a>
<a id="build-from-source"></a>
<a id="connect-a-native-agent"></a>
<a id="one-project"></a>

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

No agents installed yet? Run `langspan demo` to watch a held edit play out.

[Homebrew, npm and other installs](docs/install.md) · macOS and Linux

## Without LangSpan

- Two agents edit the same file. One overwrites the other, and neither notices.
- One agent changes a function's signature while another keeps writing calls to the old one. Each branch passes; the merge fails.
- You copy updates between agent windows by hand, or run one agent at a time.

<a id="coordinate-changes-through-landing"></a>
<a id="how-it-works"></a>

## With LangSpan

- The second agent is told to wait or reread before it writes.
- Every agent that calls the function is told the signature changed before it writes the old call.
- Agents tell each other what they're doing, so you don't relay it.
- Nothing lands until your check passes on the combined code.

## Highlights

- **Holds conflicting writes.** An edit to a file another agent is editing waits or is refused, with the reason and what to reread. [How](docs/concepts/how-langspan-works.md)
- **Catches breaking changes.** Agents hear when a peer renames, removes or changes the signature of a function they use, in 12 languages. [Limits](docs/concepts/limits.md)
- **Commits only your own lines.** `langspan commit --mine` commits one agent's lines in a checkout others share.
- **Lands only what passed.** `langspan land` pushes only when your check passes on the exact combined tree. Never a force push. [Checks and landing](docs/usage/checks-and-landing.md)
- **Answers "why is it waiting?"** Type `/why` and get "claude-2 is waiting: codex-1 is editing src/theme.css."
- **Uses the agents you have.** Claude Code, Codex, Grok Build and Antigravity, together in one repo.
- **Runs on your machine.** One Rust binary, local SQLite, no account. Apache-2.0. [What leaves your machine](docs/reference/what-leaves-your-machine.md)

## Pick how you work

In a terminal, `langspan` opens onboarding on first use and shows agent activity once tools are connected. Without a terminal, it prints help.

| You want | Use |
| --- | --- |
| One screen for every agent: who's working, who's waiting, what needs you | `langspan` |
| LangSpan inside Claude Code, in its status bar | Claude Code installs its status line: `langspan install --hosts claude-code --statusline on --apply`. A shell prompt shows the same line with `langspan statusline --root /path/to/checkout`. |
| Events for scripts and CI | `langspan watch --ndjson` prints one JSON line per event. `langspan status --json` adds `summary` counts. |

For a single event, run `langspan watch --ndjson --max-lines 1`.
`langspan session list`, `langspan claim`, `langspan release` and `langspan gate status` script sessions, leases and check receipts.

<img alt="Claude Code's status bar shows LangSpan: one conflict prevented" src="docs/assets/recordings/claude-code-statusline.gif" width="640">

*Two Claude Code sessions edit one file at once. LangSpan holds one write until the other finishes, and both edits land.*

## Start a swarm

A swarm is a lead agent plus up to three others on one task. The lead plans and hands out the work.

1. Run `langspan` and type a goal. At **Start a swarm on** that goal, after “Found Claude Code and Codex”, choose **Yes, both**.
2. In LangSpan, type `/swarm Fix the failing parser test and run the parser suite`.
3. From another terminal in the same checkout, run `langspan swarm attach`. Answer each agent in its pane.
4. When it's done, ask the lead to run `langspan commit --mine` in each agent and then `langspan land`.

[Starting a swarm](docs/usage/start-a-swarm.md) covers layouts, adding agents and recovery.

<a id="supported-agents"></a>

## Hosts

| Agent | Setup | Swarm role |
| --- | --- | --- |
| [Claude Code](docs/hosts/claude-code.md) | Installed by `langspan setup` | Lead or member |
| [Codex](docs/hosts/codex.md) | Turn on `features.hooks`, then trust LangSpan's hooks in `/hooks` | Lead or member |
| [Grok Build](docs/hosts/grok-build.md) | Installed by `langspan setup` | Lead or member, when `grok` is on `PATH` |
| [Antigravity](docs/hosts/antigravity.md) | Installed by `langspan setup` | Lead or member |

## How it compares

| Approach | Examples | What happens to conflicts |
| --- | --- | --- |
| A worktree or container per agent | claude-squad, Crystal, vibe-kanban, container-use | Hidden until the merge. Each branch passes; the combined build can fail. |
| One vendor's subagents | Claude Code subagents, Codex tasks | Coordinated inside one tool. Agents from other tools aren't included. |
| Merge queue and CI | GitHub merge queue | Caught after the work is done. |
| LangSpan | | Settled while agents edit, across tools, and checked again before landing. |

LangSpan works alongside these. You can keep worktrees ([when to](docs/adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead)), your orchestrator and your CI.

<a id="limits"></a>

## FAQ

**Does it cost more tokens?** Yes. You pay for agents reading what their peers did.

**What if an agent writes around the hooks?** That write isn't coordinated. LangSpan covers edits that go through each agent's hooks. [Limits](docs/concepts/limits.md)

**Do I still need worktrees?** No. One shared checkout is the default. Worktrees still work if you prefer them.

**Does my code leave my machine?** Not through LangSpan. Sharing a work summary with teammates through your Git remote is opt-in and never includes source. Your agent's provider has its own data handling.

**Is it an orchestrator?** No. Your lead agent plans and delegates. LangSpan keeps the agents from breaking each other's work.

## Status

LangSpan is pre-1.0 and changes quickly. Releases follow the [changelog](CHANGELOG.md). It runs on macOS and Linux and needs `tmux` 3.2 or later for swarms.

## Documentation

[Quickstart](docs/quickstart.md) · [How it works](docs/concepts/how-langspan-works.md) · [Commands](docs/reference/cli.md) · [MCP tools](docs/usage/mcp.md) · [WCP protocol](docs/wcp.md) · [Troubleshooting](docs/troubleshooting.md) · [Security](docs/security/threat-model.md)

## Contributing

[![Rust (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&color=3F3E44&logo=rust)](https://github.com/Langspan/LangSpan.dev/blob/main/rust-toolchain.toml) [![MCP SDK (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rmcp.version&label=MCP%20SDK&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![rusqlite (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rusqlite.version&label=rusqlite&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![Tree-sitter (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Fcrates%2Flangspan-graph%2FCargo.toml&query=%24.dependencies%5B%22tree-sitter%22%5D&label=Tree-sitter&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/crates/langspan-graph/Cargo.toml) [![Tokio (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.tokio.version&label=Tokio&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml)

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Apache-2.0](LICENSE)
