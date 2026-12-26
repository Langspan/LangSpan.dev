# Quickstart

**For:** a developer who has Claude Code, Codex, Grok Build or the Antigravity CLI and
wants to see two agents work on one project with LangSpan.
**Covers:** installing LangSpan, connecting your tools, two agents at once,
finished work reaching your main branch, and starting a team.
**Before you start:** you need macOS or Linux, Git 2.45 or later, one coding
tool that you have started once and signed in to, and a project in Git with a
remote, such as GitHub.

## 1. Install

Close Claude Code first: setup writes `~/.claude.json`, and a running Claude
Code can overwrite it. From the Git checkout where your agents will work, run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

The script checks the download against the release's `SHA256SUMS`. It
installs `langspan` in `~/.local/bin` without root and, in an interactive
terminal, runs `langspan setup`, which asks before it changes anything. If the script prints two lines
that put `~/.local/bin` on your `PATH`, run both. To install with Homebrew or npm,
verify the download yourself or install by hand, see the
[install guide](install.md).

## 2. Connect your agent

If the script did not run setup, run:

```shell
langspan setup
```

Run it in your project. It shows one plan, with the tools it found and each
file it would change, and asks once: `Set this up? [Y/n]`. Nothing changes until
you answer yes. It
adds LangSpan's status line to Claude Code and Grok Build, and keeps one you
already have. For Codex, enable `features.hooks`; setup then shows LangSpan's
Codex hooks and asks about them on their own.

If the project already says how it is checked, in `.langspan/land.json`, the
plan also shows the remote, the branch and that check, and your yes covers
them. If not, your agent
[asks you once](usage/checks-and-landing.md#landing-by-itself) which command
checks the project. Before your yes LangSpan pushes nothing.

To check the setup at any time, run:

```shell
langspan doctor
```

It names each fault with the command that fixes it, or says `Nothing needs
attention.` Your first agent session registers the workspace. [Troubleshooting](troubleshooting.md)
explains each problem.

## 3. Let two agents work

1. Open a new session in your project and ask for a change. A session that was
   open before the setup doesn't use LangSpan yet.
2. Open a second session, in the same tool or another, and ask for a different
   change.
3. Run `langspan`. It shows who is working, where and on what.

After your yes to `langspan setup`, each session makes its changes in its own
copy of the project, and your own folder stays yours. Claude Code and Grok Build
are told where their copy is before their first change. In Codex and Antigravity
the first edit is refused once, with the place of the copy.

Each agent is told what the others are changing. When one changes a function,
the agents that work on files that name it hear about it.

## 4. See the finished work arrive

When an agent has finished a piece, it commits. LangSpan puts the commit on the
newest version of your main branch, runs your check on exactly that and pushes
it if the check passes. If it fails, or clashes with other work, the agent is
told and repairs it.

Run `git fetch` and `git log origin/main` to see it.
[Checks and landing](usage/checks-and-landing.md) covers every option, and how
to turn it off.

## 5. Start a team

To put several agents on one goal, tell your coding tool: "Start a team on
this: fix the failing parser test and run the parser suite." Your conversation
leads: it splits the work, starts the other agents and tells you who is done or
stuck. [Start a team](usage/start-a-team.md) says how it works in each tool.

Each agent of a team that changes something works in a copy of its own, too.
Where agents share a folder, for example before setup, only one at a time can
write a file:

- A second edit of the same function is refused, and the agent is told who has
  the file. It rereads the file and tries again, or does other work first.
- A second edit elsewhere in the file waits a moment for the first to end.
- `langspan commit --mine` commits one agent's lines and leaves the others' alone.

[When agents share a folder](concepts/shared-checkout.md) shows the messages.

## Next steps

- Connect your host in detail: [Claude Code](hosts/claude-code.md),
  [Codex](hosts/codex.md), [Grok Build](hosts/grok-build.md) or
  [Antigravity](hosts/antigravity.md).
- [Common tasks](common-tasks.md): commit, land, message and look up names.
- [How LangSpan works](concepts/how-langspan-works.md): the parts and one hook
  call.
- [Documentation index](README.md): every page.

## Remove LangSpan

The first command shows what would change. The second removes the hooks, MCP
entries and skill, stops the coordinator, and deletes its state
directory and the program in `~/.local/bin`, where the install script puts it.

```sh
langspan uninstall --purge
langspan uninstall --purge --apply
```
