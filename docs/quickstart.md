# Quickstart

**For:** a developer who has Claude Code, Codex or Cursor and wants to see
LangSpan coordinate two agents.
**Covers:** installing LangSpan, connecting your agents, seeing a refusal
without an agent, and removing everything. It takes about five minutes.

You need macOS or Linux, Git, and one agent host installed.

## 1. Install

Close Claude Code. To install the latest release, run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

The script checks the download against the release's `SHA256SUMS`. It
installs `langspan` in `~/.local/bin` without root and doesn't run setup. To
verify the download yourself or install by hand, see the
[install guide](install.md).

## 2. Connect your agents

Run setup:

```shell
langspan setup
```

Setup shows one plan and asks once. It connects the agent hosts it finds,
starts the coordinator as a login service and runs `langspan doctor`. In Codex,
review and trust the hooks with `/hooks`.

## 3. See a refusal without an agent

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

## 4. Try it with two agents

In one checkout of a Git repository, open two agent sessions.

1. Ask the first session to change a function, and leave its edit waiting at the
   permission prompt.
2. Ask the second session to change the same function. LangSpan names the first
   session's work in the second session's context and refuses the overlapping
   edit.
3. After the first edit completes, the hold ends and the second session can
   retry.
4. Ask each session to commit with `langspan commit --mine`. Each commit takes
   only that session's lines.

To watch both sessions, run `langspan dashboard --open`. To see the page before
you run any agents, run `langspan dashboard --demo --open`, which shows labeled,
simulated data.

## 5. Remove LangSpan

The first command shows what would change. The second removes the hooks, MCP
entries, skill and login service, stops the coordinator and deletes its state
directory. The third deletes the binary.

```sh
langspan uninstall --purge
langspan uninstall --purge --apply
rm "$(command -v langspan)"
```

## Next

- [How LangSpan works](concepts/how-langspan-works.md)
- [Documentation index](README.md): how-to guides, reference and concepts
