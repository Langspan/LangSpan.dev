<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**Put several coding agents on one feature. Get one working change.**

[![Latest release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![npm](https://img.shields.io/npm/v/langspan?style=flat-square&labelColor=151513&color=3F3E44)](https://www.npmjs.com/package/langspan) [![Checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![License: Apache-2.0](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](LICENSE)

LangSpan tells coding agents what the others in the same repository are changing, and holds an edit that would overwrite another agent's work. It checks each finished piece on the newest version of the branch before it lands.

Tools that give each agent its own worktree avoid conflicts until the merge, where they break your build. LangSpan settles them while Claude Code, Codex, Grok Build and Antigravity are still editing.

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

It runs on macOS and Linux. The script checks the download, installs one program in `~/.local/bin` and shows what it would connect. Nothing changes until you answer yes. [Homebrew, npm and installing by hand](docs/install.md).

<img alt="Claude Code's status bar shows LangSpan and how many sessions are working" src="docs/assets/recordings/claude-code-statusline.gif" width="640">

## The first minute

1. Run `langspan demo`. It needs no agent: two example sessions edit one file, and you see the second one refused with the reason.
2. Open two agent sessions in one checkout and give them work. Each is told what the other is changing.
3. If both edit the same function, the second edit is refused. The agent is told who holds the function and what to reread.
4. When an agent changes a function's signature, the agents working on files that use it are told, with the lines to fix.
5. `langspan commit --mine` commits one agent's lines and leaves the others' alone. `langspan land` runs your check on the result and pushes only if it passes, never with force.

The [quickstart](docs/quickstart.md) goes through this step by step.

## Pick how you work

LangSpan has no screen of its own: your agents' status lines show it. In a terminal, `langspan` prints a short status, or before setup, what `langspan setup` would do.

| You want | Use |
| --- | --- |
| Who works, who waits and what needs you | `langspan` |
| The same in Claude Code's status bar | Claude Code installs its status line: `langspan install --hosts claude-code --statusline on --apply`. A shell prompt shows the same line with `langspan statusline --root /path/to/checkout`. |
| Status for scripts and CI | `langspan status --json` adds `summary` counts. |

`langspan session list`, `langspan claim`, `langspan release` and `langspan gate status` script sessions, leases and check receipts.

## Start a swarm

A swarm is a lead agent plus up to three others on one task. The lead plans and hands out the work.

1. Run `langspan setup`, read its plan and answer yes. It connects the tools it finds.
2. In your checkout, run `langspan swarm start --lead claude-code --with codex --goal "Fix the failing parser test and run the parser suite"`. It needs `tmux` 3.2 or later.
3. Answer each agent in its pane. `langspan swarm attach` returns to the agent waiting for you.

[Start a swarm](docs/usage/start-a-swarm.md) covers adding agents and recovery.

<a id="supported-agents"></a>

## Hosts

| Agent | Setup | Swarm role |
| --- | --- | --- |
| [Claude Code](docs/hosts/claude-code.md) | Installed by `langspan setup` | Lead or member |
| [Codex](docs/hosts/codex.md) | Turn on `features.hooks`; `langspan setup` shows LangSpan's hooks and asks you to approve them | Lead or member |
| [Grok Build](docs/hosts/grok-build.md) | Installed by `langspan setup` | Lead or member |
| [Antigravity](docs/hosts/antigravity.md) | Installed by `langspan setup` | Lead or member |

<a id="limits"></a>

## Limits

- LangSpan sees edits that go through an agent's hooks. It doesn't hold your editor, or a program an agent starts that writes files by itself.
- Matches between a function and the files that use it are by name, not by type.
- It works on one computer. Agents on two computers don't see each other.
- It is not a security boundary: an agent that wants to get around it can.
- It costs tokens, because agents read what the others did.
- It is before 1.0, and commands still change. The [changelog](CHANGELOG.md) lists what did.

[Limits in detail](docs/concepts/limits.md)

## FAQ

**Do I still need worktrees?** No. One shared checkout is the default. Worktrees [still work](docs/adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead).

**Does my code leave my machine?** Not through LangSpan. It has no account and no telemetry; `langspan land` pushes to your own Git remote. [What leaves your machine](docs/reference/what-leaves-your-machine.md)

**Is it an orchestrator?** No. Your lead agent plans and delegates. LangSpan keeps the agents from breaking each other's work.

## Documentation

[Quickstart](docs/quickstart.md) · [How it works](docs/concepts/how-langspan-works.md) · [Commands](docs/reference/cli.md) · [MCP tools](docs/usage/mcp.md) · [Troubleshooting](docs/troubleshooting.md) · [Security](docs/security/threat-model.md) · [All pages](docs/README.md) · [Contributing](CONTRIBUTING.md)

## Credits

The landing design uses ideas from Anthropic's post on [Scion](https://www.anthropic.com/research/redesigning-source-control), from Meta's [Mononoke and Sapling](https://github.com/facebook/sapling), and from [CarterT27/scion](https://github.com/CarterT27/scion). No code was copied.

[Apache-2.0](LICENSE)
