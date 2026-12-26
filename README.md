<h1><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/langspan-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/brand/langspan-lockup-light.svg">
  <img alt="LangSpan" src="docs/assets/brand/langspan-lockup-light.svg" width="288" height="80">
</picture></h1>

**Keep your AI coding tools. Get them working together.**

[![Latest release](https://img.shields.io/github/v/release/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&display_name=tag&sort=date&color=A34A34)](https://github.com/Langspan/LangSpan.dev/releases/latest) [![npm](https://img.shields.io/npm/v/langspan?style=flat-square&labelColor=151513&color=3F3E44)](https://www.npmjs.com/package/langspan) [![Checks on main](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml/badge.svg?branch=main&event=push)](https://github.com/Langspan/LangSpan.dev/actions/workflows/check.yml) [![License: Apache-2.0](https://img.shields.io/github/license/Langspan/LangSpan.dev?style=flat-square&labelColor=151513&color=3F3E44)](LICENSE)

You have two AI coding agents working on one project. One renames a function. The other is still writing code that calls the old name. Both tell you they're done. Then you run it, and it breaks.

Nobody told either of them what the other was doing, so you're the one who finds out.

LangSpan is a small program on your computer that connects them:

<a id="supported-agents"></a>

- **You keep your tools.** Stay in [Claude Code](docs/hosts/claude-code.md), [Codex](docs/hosts/codex.md), [Grok Build](docs/hosts/grok-build.md) and [Antigravity](docs/hosts/antigravity.md). Use one or several.
- **Your agents know about each other.** Each one is told what the others are working on, so it can deal with a clash while it's still working.
- **Finished work goes in by itself, if you want that.** LangSpan tests each piece on top of your newest main branch. If it passes, it's pushed. If it doesn't, the agent gets it back. You're asked before the first push.

Close Claude Code if it's open, because setup changes its settings. Then go to your project and run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

Free and open source, for macOS and Linux. No account, no tracking. It shows you what it would add to the settings of your tools and of Git, and asks first. After that, it runs in the background only while your agents work.

[Homebrew, npm and other ways to install](docs/install.md) · [What leaves your machine](docs/reference/what-leaves-your-machine.md)

## Back to that renamed function

This time, LangSpan is there. We asked Codex to rename `fetch_user` to `load_user`, and a moment later Claude Code to add a page that uses `fetch_user`. We told neither about the other. Before it wrote any code, Claude Code said:

> The other session is renaming `fetch_user` to `load_user`, so I'll check where that stands before I write the import.

It wrote its page with the new name. Codex had finished the rename by then, and its tests passed. Still, it checked once more:

> LangSpan flagged another session adding a newest-users page that may call `fetch_user`. I'll check for that page and any new references before finishing.

The page already used the new name, and all tests passed. Nobody had to step in.

*Real sessions of Codex and Claude Code in one folder, in their own words.*

And if Claude Code, Codex or Grok Build writes the old name anyway, it gets a note like this one:

```text
"app/views.py":31 calls "fetch_user", which was renamed to "load_user"
in "app/users.py" by claude-code.alice 2m ago: "def load_user(id)".
```

*Shortened, with example names.*

The note works for Python, TypeScript, Go, Rust, Java and [other languages](docs/usage/look-up-symbols-and-affected-files.md).

## See it happen

Here are two Claude Code sessions with the same two jobs. The first renames `fetch_user` to `load_user`. The second is then asked for a page that uses `fetch_user`. Before it writes anything, it says that another session is renaming that function. Then it writes its page with the new name.

<img alt="Two Claude Code sessions, one above the other. The first renames fetch_user to load_user. The second is asked for a page that uses fetch_user, says that another session is renaming it, and uses the new name" src="docs/assets/recordings/two-agents-one-rename.gif" width="760">

*A real recording of two Claude Code sessions in one folder, at double speed.*

That's what LangSpan looks like: your own tool, with an agent that knows what's going on around it.

## Finished work goes in by itself

The agents above shared one folder. Normally, after your yes to the setup, each session works in its own copy of your project. Your own folder stays yours.

When an agent finishes a piece, it commits. LangSpan puts it on top of your newest main branch and runs your tests on exactly that.

```mermaid
flowchart LR
    Done["An agent<br/>finishes a piece"] --> Tests{"Do your tests pass<br/>on the newest main?"}
    Tests -->|"yes"| Main["Pushed to your<br/>main branch"]
    Tests -->|"no"| Back["Back to the agent,<br/>with the reason"]
```

If one of several pieces breaks the tests, only that one goes back. Your own folder doesn't change until you pull.

### You say yes first

Your agent asks you once which command tests your project, and suggests the one it finds, such as `npm test`. Then, before anything is pushed, you see this question:

```text
Push to main of https://github.com/you/shop.git?
Check before each push: npm test
Repository: /Users/you/work/shop
From then on, finished work that passes goes there by itself.
```

From then on, work that passes goes in without waiting for you to read it, so pick a check you trust.

Your yes covers exactly this project, address, branch and check. If one of them changes, you're asked again. If you say no, nothing is pushed, no agent asks again, and `langspan line on` brings the question back. Your agents can't answer for you, and LangSpan never forces a push.

Would you rather read everything first, or merge only through pull requests? Run `langspan line off` in the project to turn the pushing off. Your agents keep their copies and still hear about each other. When you want their work, `langspan line land` brings it into your folder. [More about checks and pushing](docs/usage/checks-and-landing.md)

## Try it with two agents

You need Git 2.45 or newer, a project with at least one commit and a remote, such as GitHub, and at least one of the four tools.

1. **Install LangSpan** from your project's folder, with the line at the top. If the installer shows two lines for your `PATH`, run both. If it didn't ask you anything, run `langspan setup`. For Codex, it asks separately.
2. **Open two new sessions**, in the same tool or two different ones.
3. **Give both of them work, one right after the other**, with a function of your own. Each agent hears about the other. The first one gets:

   ```text
   Rename fetch_user to load_user, update every place that calls it, and add a test for each of those places.
   ```

   The second one gets:

   ```text
   Add a page that shows the newest users. Use fetch_user.
   ```

The [quickstart](docs/quickstart.md) goes through every step. Stuck? Run `langspan doctor`.

For something bigger, tell your agent in Claude Code, Codex or Antigravity: "Start a team on this: fix the failing parser test and run the parser suite." It splits the work and starts the others. [Start a team](docs/usage/start-a-team.md)

## FAQ

**I already give each agent its own worktree. Why would I need this?**<br>
Worktrees keep agents out of each other's files, but the surprise comes when you merge. LangSpan tells each agent what the others are working on before it gets that far. It also makes a copy of the project for each agent. In our test with Claude Code, four agents at a time brought their work to main about a third sooner than in plain worktrees. [How we tested](docs/evidence/three-ways-of-working/README.md)

**Can't Claude Code do this by itself?**<br>
Partly. Its sessions can send each other messages. LangSpan also connects your other tools, tells agents about each other without anyone writing a message, and tests and pushes what they finish.

**I already have CI and pull requests. What's left for LangSpan?**<br>
The time before that. CI finds a clash once the work is done. LangSpan tells the agents about each other while they're still writing.

**What if two agents want the same file?**<br>
In their own copies, both can work, and a clash comes back to the one that commits second. In a shared folder, one waits a moment or is told who has the file.

**Where do the copies live, and what about my `.env` files?**<br>
In `~/.local/state/langspan/folders`. Each one is a Git clone that shares your project's history on disk. Name your `.env` in a file called `.worktreeinclude`, and LangSpan copies it along. Your agent installs the dependencies there, as after a fresh clone.

**Does my code leave my machine?**<br>
LangSpan pushes only to your own Git remote, after your yes. If you ask Codex for something, Claude Code may see a short line about it, and so does its AI provider. [More](docs/reference/what-leaves-your-machine.md)

**What does it cost?**<br>
LangSpan is free. Your AI tools use some more tokens for the short notes about each other's work. `langspan status` shows an estimate.

**How do I get rid of it?**<br>
Run `langspan uninstall --purge` to see what would go, and add `--apply` to do it. If an agent still has work that isn't on main, it stops and shows you where. If you installed with Homebrew or npm, remove it there too.

[More questions](docs/faq.md)

## Documentation

[Quickstart](docs/quickstart.md) · [How it works](docs/concepts/how-langspan-works.md) · [What LangSpan sees and what it doesn't](docs/concepts/limits.md) · [Commands](docs/reference/cli.md) · [MCP tools](docs/usage/mcp.md) · [Troubleshooting](docs/troubleshooting.md) · [Security](docs/security/threat-model.md) · [Changelog](CHANGELOG.md) · [All pages](docs/README.md)

[Report a problem](https://github.com/Langspan/LangSpan.dev/issues) · [Help build it](CONTRIBUTING.md)

## Credits

How finished work goes in uses ideas from Anthropic's post on [Scion](https://www.anthropic.com/research/redesigning-source-control), Meta's [Mononoke and Sapling](https://github.com/facebook/sapling) and [CarterT27/scion](https://github.com/CarterT27/scion). No code was copied.

[Apache-2.0](LICENSE)
