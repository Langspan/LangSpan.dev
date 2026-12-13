# Quickstart

**For:** a developer who has Claude Code, Codex, Cursor or the Antigravity
CLI and wants to see LangSpan coordinate several agents on one task. A swarm
starts Claude Code, Codex or Antigravity; Cursor works with
[two sessions you open yourself](#two-sessions-you-open-yourself).
**Covers:** installing LangSpan, connecting your agent, starting a swarm,
seeing a refused edit and landing the result. It is the long version of the
README's quickstart.
**Before you start:** you need macOS or Linux, Git, `tmux` 3.2 or later, and
one agent host that you have started once and signed in to. Work from a Git
checkout. Without `tmux`, follow
[two sessions you open yourself](#two-sessions-you-open-yourself) instead of
step 3.

## 1. Install

Close Claude Code first: setup writes `~/.claude.json`, and a running Claude
Code can overwrite it. From the Git checkout where your agents will work, run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

The script checks the download against the release's `SHA256SUMS`. It
installs `langspan` in `~/.local/bin` without root and, in an interactive
terminal, opens the setup guide. If the script prints a line that adds
`~/.local/bin` to your `PATH`, run it. To install with Homebrew or npm,
verify the download yourself or install by hand, see the
[install guide](install.md).

## 2. Connect your agent

If the installer opened the guide, continue there. Otherwise, run this from
your checkout:

```shell
langspan setup --interactive
```

In **Choose agents**, use Space to select your host and Enter to review its
hooks and configuration. Review the files the plan changes, then apply them.
Then start your agent in this checkout. The guide waits until LangSpan has
seen the agent's startup hook and an MCP briefing there, and says when the
connection is verified; you can exit and resume later. In Codex, enable
`features.hooks` and use `/hooks` to review and trust the LangSpan hooks.

To land work later, the repository needs a landing policy: the branch agents
land on and the command that must pass before a push. Choose
**More actions**, then **Review repository policy**, or run
`langspan setup repository` from the checkout. The release branch comes from
the chosen remote's default branch.

Choose **Open LangSpan** when setup finishes. From then on, `langspan` in a
terminal opens the terminal interface. For a still welcome screen, set
`LANGSPAN_NO_ANIMATION=1`. For plain text without color or animation, set
`NO_COLOR=1`.

To check the setup at any time, run:

```shell
langspan doctor
```

Each line starts with `ok`, or with `FIX` and the command that fixes it.
On a new install, `doctor` reports that no workspace is registered yet; your
first agent session registers one. [Troubleshooting](troubleshooting.md)
explains each problem.

## 3. Start a swarm

A swarm is a group of agents working on one task in `tmux` panes. The lead
plans the work and hands parts to the other members.

1. In LangSpan, press `n` for **Start a swarm**.
2. Pick a lead and one member. Use up and down to select each role and Space
   to pick the host you connected. Press Enter to open their panes.
3. In the lead's pane, give it a task with a check you can review. For
   example: "Fix the failing parser test. Ask the other agent to check the
   callers, then run the parser suite and show me the result."

The control pane shows each member and the task it claimed. Press `w` to go
to an agent that is waiting for you, and answer permission prompts in that
agent's own pane. Closing the outer terminal leaves the swarm running; run
`langspan swarm attach` to return. [Start a swarm](usage/start-a-swarm.md)
covers layouts, each host's limits as a lead, and recovery.

## 4. See a refused edit

When one agent edits a function, LangSpan holds it until that edit ends. If
another agent tries to change the same function meanwhile, its hook refuses
the edit and tells it which session holds the function. The agent can choose
other work or retry after it rereads the file. A lead's own edits to files
the repository keeps are refused too, with the name of a member to hand them
to.

The terminal interface shows held edits and refusals as they happen. To see a
refusal without waiting for one, run the [demo](#optional-example-without-an-agent).

## 5. Land the result

Ask the lead to have each agent commit its own lines with
`langspan commit --mine` and land the commits with `langspan land`. Claude
Code agents have a landing skill for these steps. `land` replays the
commits onto the newest tip of the branch your landing policy names, runs
the policy's command on exactly that result, and pushes only if it passes. A
landing prints a line that starts with `LANDED`.
[Checks and landing](usage/checks-and-landing.md) covers every option.

## Check that it worked

1. Run `langspan status`. It lists the workspace and the swarm's sessions.
2. Run `git log --stat`. Each agent's commit holds only its own lines.
3. In the terminal interface, the **Swarm** section shows the members and
   their tasks, and **Lanes** shows each session's recent activity.

## Two sessions you open yourself

Without `tmux`, open two agent sessions yourself in one checkout of a Git
repository.

1. Ask the first session to change a function, and leave its edit waiting at
   the permission prompt.
2. Ask the second session to change the same function. LangSpan names the
   first session's work in the second session's context and refuses the
   overlapping edit.
3. Approve the first edit. Its hold ends, and the second session can retry.
4. Ask each session to commit with `langspan commit --mine`. Each commit takes
   only that session's lines.

Run `langspan dashboard --open` to watch both sessions, the files each one
edited, and the refused write in a browser. To see the dashboard before you
run any agents, run `langspan dashboard --demo --open`, which shows labeled,
simulated data.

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
- [Common tasks](common-tasks.md): swarms, commit, land, message and look up
  names.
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
