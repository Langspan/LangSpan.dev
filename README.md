<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**Keep your AI coding tools. Get them working together.**

[![Latest release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![npm](https://img.shields.io/npm/v/langspan?style=flat-square&labelColor=151513&color=3F3E44)](https://www.npmjs.com/package/langspan) [![Checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![License: Apache-2.0](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](LICENSE)

Do you let more than one AI coding agent work on the same project? They can't see each other. One renames a function while another still writes calls to the old name, and you find out later, when something breaks.

LangSpan is a small program on your computer that connects them:

- **You keep your tools.** Claude Code, Codex, Grok Build and Antigravity work the way you know them.
- **Your agents know about each other.** Each one is told what the others are changing. If two changes collide, the agent is told, so it can sort that out.
- **Finished work goes in on its own once it passes your tests.** If it fails them, it goes back to the agent. You say yes to this once for each project. Before that, LangSpan pushes nothing.

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

It runs on macOS and Linux, and shows what it would change before it asks you. [Homebrew, npm and other ways to install](docs/install.md). To remove all of it, run `langspan uninstall --purge --apply`.

```mermaid
flowchart TD
    You["<b>You</b><br/>ask for work in the tools you already use"]
    One["<b>One agent</b><br/>for example in Claude Code"]
    Two["<b>Another agent</b><br/>for example in Codex"]
    Lang["<b>LangSpan</b><br/>runs quietly on your computer and<br/>knows who is changing what"]
    Tests{"Do your<br/>tests pass?"}
    Main["<b>Your main branch</b><br/>on GitHub, for example"]

    You --> One
    You --> Two
    One <-->|"I'm changing this. What are the others doing?"| Lang
    Two <-->|"Someone is in that function, wait a moment"| Lang
    Lang -->|"an agent finished a piece"| Tests
    Tests -->|"yes"| Main
    Tests -->|"no, back to the agent"| Lang
```

## How you use it

1. In your project, run `langspan setup` if the install didn't, and answer its questions.
2. Open a new session in the tool you like and ask for work, as always. Open a second one, in the same tool or another, and give it something else.
3. When an agent has finished a piece, it commits. LangSpan tests the piece on top of the newest version of your main branch and pushes it if it passes. It never forces a push.

If the project doesn't say yet how it is tested, your agent asks you once.

Do you want several agents on one goal? Tell your agent: "Start a team on this: fix the failing parser test and run the parser suite." It splits the work and starts the others. [Start a team](docs/usage/start-a-team.md)

LangSpan has no window of its own. Type `langspan` to see who is working, or look at the status line in Claude Code:

<img alt="Claude Code's status bar shows LangSpan and how many sessions are working" src="docs/assets/recordings/claude-code-statusline.gif" width="640">

The [quickstart](docs/quickstart.md) goes through this step by step.

<a id="supported-agents"></a>

## Tools it works with

| Tool | Where its agents work | Starts a team |
| --- | --- | --- |
| [Claude Code](docs/hosts/claude-code.md) | In a copy of the project that LangSpan makes for each session | Yes |
| [Codex](docs/hosts/codex.md) | In your project folder. It hands in finished work with `langspan land`. Setup asks you to approve LangSpan in Codex. | Yes |
| [Grok Build](docs/hosts/grok-build.md) | In a copy, like Claude Code | Not by itself: you open its sessions |
| [Antigravity](docs/hosts/antigravity.md) | In a copy, like Claude Code | Yes |

LangSpan makes the copies once you have said yes to letting it push finished work. Until then, every agent works in your project folder.

<a id="limits"></a>

## Limits

- LangSpan sees the edits your agents make with their own tools. It doesn't see your editor, or what a program writes that an agent starts.
- It finds the places that use a function by name, so it can miss one or warn for nothing.
- It works on one computer. Agents on two computers don't see each other.
- If your main branch takes only pull requests, LangSpan pushes nothing there and says so.
- It prevents accidents. It doesn't stop an agent that wants to get around it.
- It costs tokens, because agents read what the others did.
- It is before 1.0, and commands still change. The [changelog](CHANGELOG.md) lists what did.

[Limits in detail](docs/concepts/limits.md)

## FAQ

**What if two agents want the same file?** In a shared folder, one waits a moment or is told who has it. In separate folders both can edit, and a clash comes back to the agent when it commits.

**Do I still need worktrees?** No. Once you've said yes to letting LangSpan push, it makes them for you (Codex stays in your project folder). It tells agents what the others haven't merged yet.

**Does my code leave my machine?** LangSpan pushes only to your own Git remote, after your yes. But each agent sends what it sees to its own AI provider, including a short line of the others' prompts. [What leaves your machine](docs/reference/what-leaves-your-machine.md)

[More questions](docs/faq.md)

## Documentation

[Quickstart](docs/quickstart.md) · [How it works](docs/concepts/how-langspan-works.md) · [Commands](docs/reference/cli.md) · [MCP tools](docs/usage/mcp.md) · [Troubleshooting](docs/troubleshooting.md) · [Security](docs/security/threat-model.md) · [All pages](docs/README.md) · [Contributing](CONTRIBUTING.md)

## Credits

The way finished work goes in uses ideas from Anthropic's post on [Scion](https://www.anthropic.com/research/redesigning-source-control), from Meta's [Mononoke and Sapling](https://github.com/facebook/sapling), and from [CarterT27/scion](https://github.com/CarterT27/scion). No code was copied.

[Apache-2.0](LICENSE)
