<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**The shipping layer for AI coding agents.**

Agents finish their parts, but the combined change isn't ready to land. LangSpan coordinates them in one checkout: through WCP, it refuses a conflicting write, pauses a breaking change and checks the combined work before it lands. You keep your agents, Git and CI.

[One TUI](#follow-the-work-in-the-terminal); also [fully headless](#run-it-headless); also [a status bar in your own harness](#a-status-bar-in-your-harness); all powered by [WCP](docs/wcp.md).

MCP connects agents to tools; WCP connects agents to each other.

<img alt="LangSpan's terminal with four agents" src="docs/assets/recordings/story.gif" width="640">

Product demo

[![Latest stable release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![Rust checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![Core license](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/LICENSE) [![Supported release platforms: macOS and Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/#start) [![Project website](https://img.shields.io/badge/website-langspan.dev-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/)

[Claude Code](#works-inside-claude-code) · [WCP](#powered-by-wcp) · [Quickstart](#quickstart) · [Swarm](#start-a-swarm) · [Results](#what-weve-measured) · [Headless](#run-it-headless) · [Hosts](#hosts) · [Docs](#documentation)

## Works inside Claude Code

<img alt="Claude Code with the LangSpan status line" src="docs/assets/recordings/claude-code-statusline.gif" width="640">

Inside Claude Code

Ask it to plan and delegate; setup installs the skill and MCP tools, and one command adds [the status line](#a-status-bar-in-your-harness).

## Powered by WCP

An open protocol does the work: file holds, refusals, handoffs, pauses for breaking changes and check receipts. It is [WCP](docs/wcp.md): any agent or tool can speak it, and its [v0.1 behavior](spec/wcp/v0.1/spec.md) is specified and conformance-tested.

<a id="get-started"></a>
<a id="verify-the-binary"></a>
<a id="verify-a-download"></a>
<a id="build-from-source"></a>
<a id="connect-a-native-agent"></a>
<a id="one-project"></a>

## Quickstart

> [!NOTE]
> You need macOS or Linux, Git, `tmux` 3.2+, and Claude Code, Codex, Grok Build or Antigravity (`agy`), signed in.

Install from the checkout where agents will work:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

If setup didn't open, follow its PATH note and run:

```shell
langspan
```

<img alt="LangSpan's first run finds Claude Code and Codex, connects them after one approval and opens the workspace" src="docs/assets/recordings/onboarding.gif" width="640">

First run: LangSpan finds your agents and connects them with one approval.

In **Found your AI tools**, review the selected tools, approve setup and choose **Open workspace**.

> [!IMPORTANT]
> For Codex, enable `features.hooks` and trust the LangSpan hooks in `/hooks` from this checkout. Without trusted hooks, Codex edits go uncoordinated.

In a terminal, `langspan` opens one screen (1 Progress, 2 Map), with onboarding when nothing is set up; without a terminal, it prints help. Release targets, Homebrew, npm and other ways to install are in the [install guide](docs/install.md).

## Start a swarm

A **swarm** is a group of agents working on one task, each in its own pane.

<img alt="A goal typed after /swarm opens Claude Code and Codex in tmux panes beside the swarm control pane" src="docs/assets/recordings/start-a-swarm.gif" width="640">

`/swarm` with a goal starts Claude Code and Codex; `langspan swarm attach` shows their panes beside the swarm control pane.

1. In `langspan`, press `n` for **New swarm**.
2. Type a goal you can check. For example, “Fix the failing parser test. Ask the other agent to check the callers, then run the parser suite and show me the result.” Up and down select a tool, left and right set its count, and Space types into the goal. Enter opens the panes only with a goal and one to four agents.
3. `langspan swarm attach` shows the panes; the swarm control pane lists who is working. Answer an agent in its own pane.

To land the result, each agent commits its own lines with `langspan commit --mine`, then `langspan land` pushes only if the check your landing policy names passes; `langspan setup repository` creates that policy. A swarm holds up to four agents. If setup needs attention, `langspan doctor` names the fix. [Starting a swarm](docs/usage/start-a-swarm.md) covers layouts, adding members and recovery.

## Follow the work in the terminal

`langspan` is the one terminal interface. In 0.62.0, **1 Progress** shows who is working and what needs you; **2 Map** shows the files they share. In 0.63.0 (not yet released), it becomes one inline screen: type `/` for `/status`, `/why <agent>`, `/swarm <goal>`, `/stop`, `/connect` and `/doctor`. Answer permission prompts in the agent's own pane. Closing the terminal leaves the swarm running; `langspan swarm attach` [returns to it](docs/usage/start-a-swarm.md#return-to-a-swarm). [Terminal guide](docs/usage/the-live-dashboard.md#watch-from-a-terminal)

## What we've measured

<!-- generated by scripts/gen-docs.py from docs/tables/readme-result.txt and docs/claims.json; edit those, not this text -->

These figures come from dated studies of older builds, not the current release. Each sentence names its claim in [`docs/claims.json`](docs/claims.json), which recomputes the figure from the study's results.

On 29 November 2026, at build `0c32b413`, Claude Code agents on one Mac worked on a function whose new signature only the changing agent knew. Each session had its own worktree; LangSpan sent the callers notices about the changed signature and held no writes. At 2 sessions and again at 5, the combined build passed before repair in 5 of 5 trials with LangSpan (`k1-langspan-passes`). With a separate clone per session, it passed in 0 of 5, and in 0 of 5 when agents also had their peers' task descriptions (`k1-baselines-fail`). Across all 30 trials, including repairs, LangSpan used 1.25 to 1.54 times the total tokens of clones with peer task descriptions and 1.28 to 1.43 times those of plain clones (`k1-token-cost`). [Study and results](docs/evidence/k1-private-decision/README.md)

On 30 November 2026, at build `7a7a57da`, ten Claude Code sessions on one Mac worked on the same task in one shared checkout. Before repair, the combined build passed in 5 of 5 trials with LangSpan and 5 of 5 without it; LangSpan used 1.79 times the tokens per accepted task, including repairs (`k1-one-checkout`). [Ten-session study and results](docs/evidence/k1-shared-checkout-n10/README.md)

<!-- end generated -->

<a id="coordinate-changes-through-landing"></a>

## How it works

- **Checks and landing.** Your check must pass on the exact combined tree. The repository’s GitHub hook checks bot issue, pull request, comment and review bodies before publication. [Checks and landing](docs/usage/checks-and-landing.md)
- **Protection against conflicting edits.** Supported hooks hold a stale or overlapping write and tell the agent what to reread.
- **Notices about dependent code.** A local source index alerts related sessions when function signatures, names or references change. It matches names, not resolved types.
- **Session-owned lines.** `langspan check --mine -- COMMAND...` (not yet released) checks your session’s lines. `langspan commit --mine` commits them. `langspan ship BRANCH COMMIT... --pr` pushes those commits and opens or updates a GitHub pull request without touching the shared checkout.
- **Promotion toward release.** `langspan promote` prepares a tested snapshot for the default branch. Your deployment system handles production.
- **Briefings and messages.** Agents learn about related uncommitted work, and `langspan message --to-path` or `--to-symbol` delivers relevant handoffs.
- **Reusable tools and task skills.** Look up a checked example of a similar task. Claude Code gets skills for landing, recovery and its own commits. [Worked examples](docs/usage/checks-and-landing.md#worked-examples-from-finished-checked-tasks) · [Installed guidance](docs/usage/connect-a-native-agent.md#the-langspan-skill)

The terminal interface, hooks, CLI, and MCP tools use the same local coordinator. [How LangSpan works](docs/concepts/how-langspan-works.md) follows one edit through it.

## Run it headless

`langspan watch --ndjson` prints one JSON line per event.

```shell
langspan watch --ndjson --max-lines 1 --root /path/to/checkout
```

`langspan status --json` adds `summary` counts. `langspan session list`, `langspan claim`, `langspan release` and `langspan gate status` script sessions, leases and check receipts. [Headless output](docs/usage/the-day-so-far.md#follow-state-changes)

## A status bar in your harness

Claude Code installs its status line: `langspan install --hosts claude-code --statusline on --apply`. A shell prompt shows the same line with `langspan statusline --root /path/to/checkout`.

Powered by [WCP, the Workspace Coordination Protocol](docs/wcp.md).

## Hosts

<a id="supported-agents"></a>

LangSpan coordinates these four hosts, alone or in a swarm.

| Host | Coordination | Swarm |
| --- | --- | --- |
| [Claude Code](docs/hosts/claude-code.md) | Hooks, briefings, MCP tools and the status line. [Recorded swarm on macOS](docs/evidence/swarm-claude-code/README.md) | Native swarm run on 2.1.337 |
| [Codex](docs/hosts/codex.md) | Hooks, briefings and MCP tools. [Recorded swarm with Codex CLI 0.174.0](docs/evidence/swarm-host-codex/README.md) | Native swarm run on 0.174.0 |
| [Grok Build](docs/hosts/grok-build.md) | Native hooks ([ADR 0066](docs/adr/0066-grok-build-native-hooks.md)). 0.63.0 preview: [status line](docs/hosts/grok-build.md#status-line) | In the swarm picker since 0.62.0 |
| [Antigravity](docs/hosts/antigravity.md) | Edit admission, conflict and stale-source refusals, verified on `agy` 1.5.14 | Join evidence on `agy` 1.5.25 |

[Starting a swarm](docs/usage/start-a-swarm.md) covers each host's setup.

<a id="limits"></a>

## Limits

> [!WARNING]
> Coordination covers edits that go through the hooks. A write outside them, such as a script or an editor without hooks, can bypass it. In one checkout, one agent's unfinished edit can break another's build.

LangSpan runs locally and requires no LangSpan account. [Sharing through a Git remote](docs/usage/share-context-through-a-git-remote.md) is opt-in. Your coding agent's provider has its own data handling. [Limits](docs/concepts/limits.md) lists the rest.

One checkout is the default ([ADR 0046](docs/adr/0046-shared-checkout-by-default.md)). To give each agent its own worktree instead, see [when to use worktrees](docs/adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead).

## Documentation

- [Documentation index](docs/README.md): every page
- [Quickstart](docs/quickstart.md): a first swarm, from install to a landed change; try the optional example with `langspan demo`
- [Install and verify](docs/install.md): every install method, upgrades and removal
- [Concepts](docs/concepts/how-langspan-works.md): the shared checkout, landing and message delivery
- [Common tasks](docs/common-tasks.md) and [troubleshooting](docs/troubleshooting.md)
- [Command reference](docs/reference/cli.md) and [MCP tools](docs/usage/mcp.md): every command and tool
- [Workspace Coordination Protocol](docs/wcp.md): the [v0.1 specification](spec/wcp/v0.1/spec.md); `langspan mcp --tools wcp` and `langspan wcp` are not yet released
- [What leaves your machine](docs/reference/what-leaves-your-machine.md), the [security model](docs/security/threat-model.md) and the [coordination benchmark](benchmarks/coordination/README.md)
- [Contributing](CONTRIBUTING.md): set up, pinned dependencies and the [engineering guide](docs/engineering.md) · [Agent context](AGENTS.md) · [Security](SECURITY.md) · [Apache-2.0](LICENSE)
