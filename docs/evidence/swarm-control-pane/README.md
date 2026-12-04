# The swarm's control pane

A capture of the control pane ([ADR 0063](../../adr/0063-start-a-crew-from-langspan.md)
item 10; slice 2, P8 of epic #1142) while one member of a three-agent swarm
waits on a permission prompt.

## What ran

The `claude` in each pane is a stand-in, not Claude Code: a shell script that
replays Claude Code 2.1.336's recorded `SessionStart` and `PermissionRequest`
payloads (`fixtures/claude-code-2.1.336-swarm/`) through the real hook
commands. Everything else is real: the debug build of this tree, a coordinator
on a fresh state directory, a fresh home with Claude Code's LangSpan hooks
installed, a temporary Git repository, `langspan swarm start --lead
claude-code --with claude-code,claude-code --json` opening LangSpan's private
tmux server, and `langspan swarm view` in the control pane.

On macOS arm64 with tmux 3.x:

```sh
cargo build --locked --bin langspan
sh docs/evidence/swarm-control-pane/capture.sh target/debug/langspan \
  docs/evidence/swarm-control-pane/captures
```

[`capture.sh`](capture.sh) resizes the swarm's window to 120 × 40, types
`permission` into claude-3's pane, then captures the control pane, reads the
window's title and name from tmux, selects the control pane and presses `w`.

## Files

| File | What it shows |
| --- | --- |
| `captures/control-pane-120x40-waiting.ansi` | The control pane in colour (`tmux capture-pane -e`; view with `cat`) |
| `captures/control-pane-120x40-waiting.txt` | The same, as plain text |
| `captures/focus-and-title.txt` | `#{@langspan_title}`, `#{window_name}`, and the active pane before and after `w` |

## What it shows

- The flag names claude-3 and why, above the lanes, with the key that goes there.
- One lane per member, the lead first, each state in words beside its mark.
- The task ledger's progress: none yet.
- Ember in the corner beside the lanes, still, with "Waiting on you".
- The title tmux gives the terminal, `LangSpan · ⚑ claude-3 waiting:
  permission prompt · …`, and the window name `LangSpan ⚑ claude-3`.
- `w` moves focus from the control pane (`%0`) to claude-3's pane (`%3`).

"⚠ 3 not coordinated" in the header is the fresh home: the other harnesses
have no LangSpan hooks there.

This shows the interface reacting to a recorded payload. It doesn't show a
real Claude Code session's permission dialog or a person's response to the
flag; slice 2's P11 evidence covers real panes.
