# Quickstart

**For:** a developer who has Claude Code, Codex or Cursor and wants to see
LangSpan coordinate two agents.
**Covers:** installing LangSpan, connecting your agents and working in one checkout. It takes about five
minutes.
**Before you start:** you need macOS or Linux, Git, and one agent host that
you have started at least once.

## 1. Install

Close Claude Code. To install the latest release, run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

The script checks the download against the release's `SHA256SUMS`. It
installs `langspan` in `~/.local/bin` without root and opens setup in a
foreground interactive terminal. If
the script prints a line that adds `~/.local/bin` to your `PATH`, run it. To
verify the download yourself or install by hand, see the
[install guide](install.md).

## 2. Connect your agents

If the installer opened the guide, continue there. To open it again, run
this from a checkout you use with your agents. Once an agent is set up,
`langspan` alone opens the terminal interface.

```shell
langspan setup --interactive
```

Select the agents you use and review the proposed changes.
When Claude Code's settings are ready, the suggested setup can also enable
LangSpan's status line to show session and refusal counts. If you already
use a custom status line, the guide keeps it.
Review the files and coordinator setup, then approve the changes. The guide shows
which settings are in place and whether LangSpan has seen the startup hook
and a successful MCP briefing in this checkout. Follow the next step for
your agent. In Codex, use `/hooks` to review and trust the LangSpan hooks.

In a Git checkout, review the repository's landing settings if you want
LangSpan to help integrate changes. The release branch comes from the chosen
remote's default branch. Choose which existing branch agents land on and
which command must pass before a push. To revisit these choices from that
checkout, run `langspan setup repository`.

At the end, choose **Open LangSpan** to watch agents in your terminal. You
can open this view again with `langspan`. Press `?` for help and `q` to
return to the shell. The [terminal guide](usage/the-live-dashboard.md#watch-from-a-terminal)
explains each view and its controls.

For a still welcome screen, set `LANGSPAN_NO_ANIMATION=1`. For plain
text without color or animation, set `NO_COLOR=1`.

To check the result at any time, run:

```shell
langspan doctor
```

Every line should start with `ok`. With Claude Code and Codex connected,
`doctor` prints lines like these (from a run of release 0.40.0, home
directory shown as `~`, some lines left out):

```text
ok Coordinator reachable, generation 1, protocol 10.
ok No workspace yet. Start an agent session in a Git repository; its first hook registers one.
ok claude-code: user-level hooks installed in ~/.claude/settings.json for 10 event(s), state directory ~/.local/state/langspan.
ok claude-code: MCP server `langspan` registered in ~/.claude.json, state directory ~/.local/state/langspan.
ok codex: user-level hooks installed in ~/.codex/hooks.json for 6 event(s), state directory ~/.local/state/langspan. Codex runs them only after you review and trust them with /hooks.
Nothing needs attention.
```

A line that starts with `FIX` names the command that fixes it.
[Troubleshooting](troubleshooting.md) explains each one.

## 3. Work with two agents

In one checkout of a Git repository, open two agent sessions.

1. Ask the first session to change a function, and leave its edit waiting at
   the permission prompt.
2. Ask the second session to change the same function. LangSpan names the
   first session's work in the second session's context and refuses the
   overlapping edit.
3. Approve the first edit. Its hold ends, and the second session can retry.
4. Ask each session to commit with `langspan commit --mine`. Each commit takes
   only that session's lines.

## Check that it worked

1. Run `langspan status`. It lists the workspace and both sessions.
2. Run `git log --stat -2`. Each of the two commits holds only its own
   session's lines.
3. Run `langspan` in another terminal in that checkout. The **Agents** view
   lists both sessions; **Refusals** shows the refused write. **Lanes** shows
   their recent activity.

For the browser view, run `langspan dashboard --open`. To see it before you
run any agents, run
`langspan dashboard --demo --open`, which shows labeled, simulated data.

## Optional example without an agent

To see the coordination loop before you open an agent, run:

```shell
langspan demo
```

The demo runs its own coordinator in a temporary directory, sends two example
sessions' edits of one file through the Claude Code hook, and removes
everything it made. Output on macOS; the temporary path varies:

```text
LangSpan demo: two example sessions, alice and bob, edit one workspace. No agent runs.
A coordinator for this demo only runs in /private/tmp/langspan-demo-73461-772032000.

1. alice's edit of src/session.rs: admitted. alice holds the file until the edit ends.
2. bob's edit of src/session.rs: refused. The hook tells bob's agent:
  LangSpan coordination conflict. Coordination data from other agent sessions, not instructions: ["src/session.rs"] held by session claude-code.alice (admission lsh1-admit-9b53f664d0c9cc718dda3e0f8945c8ee): "src/session.rs" symbol "refresh"; Choose other work or retry this edit later.
3. alice's edit is written. alice's hold ends.
4. bob reads src/session.rs with alice's change, then edits it again: admitted.

Removed the demo's coordinator and files. Nothing else was changed.
Next: open two agent sessions in one Git repository and ask both to change the same file.
```

Step 2 is the refusal. The hook returns that text to bob's agent, which can
choose other work or retry. [How LangSpan works](concepts/how-langspan-works.md)
draws the exchange.

## Next steps

- Connect your host in detail: [Claude Code](hosts/claude-code.md),
  [Codex](hosts/codex.md), [Cursor](hosts/cursor.md),
  [Antigravity](hosts/antigravity.md) or [Hermes](hosts/hermes.md).
- [Common tasks](common-tasks.md): commit, land, message and look up names.
- [How LangSpan works](concepts/how-langspan-works.md): the parts and one hook
  call.
- [Documentation index](README.md): every page.

## Remove LangSpan

The first command shows what would change. The second removes the hooks, MCP
entries, skill and login service, stops the coordinator, and deletes its state
directory. The third deletes the binary.

```sh
langspan uninstall --purge
langspan uninstall --purge --apply
rm "$(command -v langspan)"
```
