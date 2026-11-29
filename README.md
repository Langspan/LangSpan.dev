<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

LangSpan coordinates coding agents that work in one checkout of a repository at the same time. Each agent learns what the others are editing, and LangSpan refuses edits that overlap. Each agent commits only its own lines with `langspan commit --mine`.

**Result.** In a benchmark where only the change itself shows its new form, the combined build passed before repair in 5 of 5 trials with LangSpan and 0 of 5 without, at 2 sessions and again at 5. LangSpan used 28% to 43% more tokens than worktrees alone. Claude Code, one Mac, 30 trials: [evidence](docs/evidence/k1-private-decision/README.md).

```mermaid
flowchart LR
    W["Worktrees or awareness only"] -->|"agents merge late"| WF["Build fails before repair: 0 of 5"]
    L["LangSpan"] -->|"hooks refuse overlaps"| LP["Build passes before repair: 5 of 5"]
```

*Figure 1. The combined build before repair, at each of 2 and 5 sessions.*

## Quickstart

Close Claude Code. To install the latest release on macOS or Linux, run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

The script checks the download against the release's `SHA256SUMS` and installs `langspan` in `~/.local/bin`, without root. It doesn't run setup. Follow the steps it prints: add `~/.local/bin` to `PATH` if needed, run `langspan setup`, then `langspan demo`. To read the script before you run it, see the [install guide](docs/install.md#use-the-install-script).

### Install by hand

Find your platform's target. To check, run `uname -sm`.

| Platform | Target |
| --- | --- |
| macOS, Apple silicon (`Darwin arm64`) | `aarch64-apple-darwin` |
| macOS, Intel (`Darwin x86_64`) | `x86_64-apple-darwin` |
| Linux, ARM64 (`Linux aarch64`) | `aarch64-unknown-linux-gnu` |
| Linux, x86-64 (`Linux x86_64`) | `x86_64-unknown-linux-gnu` |

Close Claude Code. In an empty folder, set your target on the first line and paste the block into zsh, or bash 5.1 or later:

```sh
target=aarch64-apple-darwin
url=https://github.com/Langspan/LangSpan.dev/releases/latest/download
curl -fsSLO "$url/SHA256SUMS" &&
archive=$(awk -v t="-$target.tar.gz" 'index($2, t) { print $2 }' SHA256SUMS) &&
curl -fsSLO "$url/$archive" &&
awk -v a="$archive" '$2 == a' SHA256SUMS | shasum -a 256 -c &&
tar -xzf "$archive" &&
cd "${archive%.tar.gz}" &&
mkdir -p "$HOME/.local/bin" &&
install -m 0755 langspan "$HOME/.local/bin/langspan" &&
echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.$(basename "$SHELL")rc" &&
export PATH="$HOME/.local/bin:$PATH" &&
langspan setup &&
langspan doctor
```

The checksum line prints `OK`. Each `&&` runs the next step only if the one before succeeds, so a failed download or checksum installs nothing. On Linux without `shasum`, use `sha256sum -c` instead. The `echo` line keeps `langspan` on your `PATH` in new shells. An older bash, such as macOS's `/bin/bash`, runs pasted lines one at a time, and this block isn't tested there; use zsh.

Setup shows one plan and asks once. It connects the agent hosts it finds, starts the coordinator as a login service, and runs `langspan doctor`. On a new install, `doctor` reports that no workspace is registered yet; your first agent session registers one. In Codex, review and trust the hooks with `/hooks`.

To see a refusal before you open an agent, run `langspan demo`. The [quickstart](docs/quickstart.md) shows its output and the two-agent try-out, and how to remove LangSpan.

<a id="supported-agents"></a>

Setup connects Claude Code, Codex and Cursor when it finds them. To add Antigravity, name it with `--hosts` ([Antigravity setup](docs/usage.md#antigravity)). [Host evidence and versions](docs/reference-overview.md#current-availability) list what each run covered.

<a id="limits"></a>

**Limits.** Coordination covers edits that go through the hooks, and interface notices match names. The benchmark has two runs, both with Claude Code on one Mac, and no run with 16 or more agents. In one checkout, one agent's unfinished edit can break another's build. [Limits and what isn't verified](docs/concepts/limits.md) lists the rest.

To give each agent its own worktree instead, see [when to use worktrees](docs/adr/0046-shared-checkout-by-default.md#when-to-use-worktrees-instead). One checkout is the default ([ADR 0046](docs/adr/0046-shared-checkout-by-default.md)).

[![Latest stable release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![Rust checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![Core license](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/LICENSE) [![Supported release platforms: macOS and Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/#start) [![Project website](https://img.shields.io/badge/website-langspan.dev-3F3E44?style=flat-square&labelColor=151513)](https://langspan.dev/)

<a id="get-started"></a>
<a id="verify-the-binary"></a>
<a id="verify-a-download"></a>
<a id="build-from-source"></a>
<a id="connect-a-native-agent"></a>
<a id="one-project"></a>

## What you get

**Recorded** · Codex session, 25 November 2026 · [Full text](https://github.com/Langspan/LangSpan.dev/blob/e35aed3/docs/evidence/codex-real-host/README.md#2-a-conflicting-edit)

```text
editing now: "src/gate.rs"
Command blocked by PreToolUse hook: LangSpan coordination conflict.
```

<a href="https://langspan.dev/#edit-coordination">
  <picture>
    <source media="(max-width: 600px)" srcset="https://langspan.dev/assets/product/langspan-overview-compact.svg">
    <source media="(prefers-reduced-motion: reduce) and (prefers-color-scheme: dark)" srcset="https://langspan.dev/assets/product/langspan-card-dark-still.svg">
    <source media="(prefers-reduced-motion: reduce)" srcset="https://langspan.dev/assets/product/langspan-card-light-still.svg">
    <source media="(prefers-color-scheme: dark)" srcset="https://langspan.dev/assets/product/langspan-card-dark.svg">
    <img src="https://langspan.dev/assets/product/langspan-card-light.svg" alt="LangSpan: in a shared checkout Agent A holds src/auth/session.ts, Agent B’s overlapping request is refused, and B independently chooses tests/session.test.ts." width="1300">
  </picture>
</a>

*Illustration, authored by us; not a run. [Try the interactive example](https://langspan.dev/#edit-coordination) or view the [static version](https://langspan.dev/assets/product/langspan-card-light-still.svg).*

- **Briefings.** At session start and at each new prompt, an agent gets a short summary of related work, including uncommitted edits and linked worktrees.
- **Refused overlaps.** The hook refuses an edit that overlaps another session's hold on a file or symbol, or that starts from a stale read, and names that session.
- **Interface notices.** A local source index notices changed signatures, renames and removals in nine languages. It matches names, not resolved types.
- **Messages and declared changes.** `langspan message --to-path` or `--to-symbol` reaches the sessions working on a file or a name. [Declared changes](docs/evidence/typed-intents/README.md) and [messages](docs/evidence/message-paths/README.md) have Claude Code runs.
- **Typed refactors.** `langspan refactor rename`, `add-parameter` and `move` change one definition and its calls as one admitted edit.
- **Landing.** `langspan land` puts commits on an integration branch only when the repository's declared check passes. `langspan promote` keeps one pull request to the default branch, and a red branch stops landings.
- **Teammates on other machines.** Opt-in sharing through your Git remote publishes work metadata, not source contents.

## How it works

One Rust executable runs the local coordinator, the hooks, the CLI and a stdio MCP server, with history in a local SQLite database. No account or hosted service is required. [How LangSpan works](docs/concepts/how-langspan-works.md) draws the write flow, and [ADR 0001](docs/adr/0001-local-coordination.md) records the design.

```mermaid
flowchart LR
    Host["Agent host"] -->|"asks before a write"| Hook["Hooks"]
    Hook -->|"Unix socket"| Coord["Coordinator"]
    Coord -->|"appends events"| State[("SQLite")]
    Coord -->|"reads"| Git["Git"]
    Coord -->|"refusal or briefing"| Hook
    CLI["CLI and MCP"] -->|"same operations"| Coord
```

*Figure 2. Every interface calls the same coordinator, which is the only writer of the state.*

| Host | Status |
| --- | --- |
| Claude Code | Verified on a real host |
| Codex | Verified on a real host (codex-cli 0.171.0) |
| Antigravity, the Google host | Verified on a real host (Antigravity CLI `agy` 1.5.14): edit admission, conflict and stale-source refusals, and the install ([evidence](https://github.com/Langspan/LangSpan.dev/issues/110#issuecomment-7182408496)), with [two limits](docs/usage/connect-a-native-agent.md#antigravity). |
| Cursor | Built from documentation; not yet verified on a real host |

LangSpan no longer supports Gemini CLI; to remove an earlier install, see [the connect guide](docs/usage/connect-a-native-agent.md#removing-an-earlier-gemini-cli-install).

## Documentation

- [Documentation index](docs/README.md): quickstart, how-to guides, reference and concepts
- [Quickstart](docs/quickstart.md) and [install guide](docs/install.md)
- [Usage guide](docs/usage.md), with [MCP](docs/usage.md#mcp) and configuration
- [Concepts](docs/concepts/how-langspan-works.md): the shared checkout, landing and message delivery
- [Security model](docs/security/threat-model.md)
- [Coordination benchmark](benchmarks/coordination/README.md)

## Contributing

[![Rust (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&color=3F3E44&logo=rust)](https://github.com/Langspan/LangSpan.dev/blob/main/rust-toolchain.toml) [![MCP SDK (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rmcp.version&label=MCP%20SDK&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![rusqlite (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rusqlite.version&label=rusqlite&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![Tree-sitter (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Fcrates%2Flangspan-graph%2FCargo.toml&query=%24.dependencies%5B%22tree-sitter%22%5D&label=Tree-sitter&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/crates/langspan-graph/Cargo.toml) [![Tokio (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.tokio.version&label=Tokio&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml)

<sub>Dependency badges track the pins on main.</sub>

[Contributing](CONTRIBUTING.md) · [Engineering guide](docs/engineering.md) · [Agent context](AGENTS.md) · [Security](SECURITY.md) · [Apache-2.0](LICENSE)
