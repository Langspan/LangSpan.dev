# Claude Code swarm in tmux

Two Claude Code 2.1.337 sessions joined a fresh Git checkout on macOS 27.2
(arm64, tmux 3.8). Each quoted its role before running its first command.
The worker received the lead's message. The owner terminal then stopped
all three panes with `langspan swarm stop`.

## Acceptance for #1146

The baseline for this list was `c6d25ec1`. The four rows match the issue's
acceptance bullets, in order.

| Acceptance | Evidence already on trunk | Missing at baseline and now captured |
| --- | --- | --- |
| Join, brief, exchange a message, stop | `tests/swarm_launch.rs` runs real tmux with a stand-in for Claude. `tests/swarm_hook.rs` checks the brief. | The [pane excerpts](panes.txt) show both real agents quoting their roles. In the [coordinator events](events.jsonl), both joins precede either prompt. Event 39 records the lead sending `WILLOW-1146`, 55 the worker acknowledging it mid-turn, and 69 the stop. |
| Answer a prompt and reach a waiting pane | [Recorded Claude hook payloads](../../../fixtures/claude-code-2.1.336-swarm/README.md) and a [stand-in control pane](../swarm-control-pane/README.md). | Both panes asked for permission. The control flagged claude-2. Pressing `w` moved focus from `%0` to `%2`. The lead's message ran while the worker still waited. Accepting the worker's prompt created the empty `waiting-marker` file. See the [captures](panes.txt). |
| Inside and outside the owner's tmux | `tests/tmux.rs` compares the adapter's server settings and keys. | Two fresh clones ran alongside a separately configured owner server. In each run, `diff -u` returned 0 for its global session, server and window options, key bindings and configuration file. The original owner window survived. [Diff results](owner-diffs.txt) |
| Keyboard start through stop, with and without motion | The control pane supported Stop. The home picker and recordings were missing. | [Outside tmux, motion enabled](outside.cast) and [inside tmux, reduced motion](inside-still.cast) record the terminal interface, picker, two live agents, Stop confirmation and return to the shell. |

## What ran

The message run used the debug build with SHA-256
`e4bf3f1ce8a10dbdb2a8c22fbabcfa322c9bab9ea21c7d3d2bdc5985bf838263`.
The checkout was a clone of a repository with one empty commit. Project
hooks registered it as `orchard` with a fresh coordinator. Project settings
asked for permission for `touch` and `langspan message`. Each pane ran
the installed Claude binary with its reserved session ID and the launcher's
settings file. The test operator sent the prompts and the approval keys
through tmux. The two Claude processes ran the commands.

The two asciinema v2 recordings use independent checkouts and coordinators.
They show the same keyboard path. The second sets `LANGSPAN_NO_ANIMATION=1`
only in the shell launching LangSpan inside an existing tmux session.
The test driver sends keys to the recording terminal and uses the tmux
prefix to visit panes. It replays the recording frames and checks the
picker, joined lane and Stop confirmation in order. For slower playback,
run `asciinema play --speed 0.3` with either capture.

To repeat the keyboard runs with tmux 3.2+, Python 3, asciinema 3 and a
signed-in Claude Code on PATH, run:

```sh
cargo nextest run --locked --test claude_swarm --run-ignored only --no-capture
```

Set `LANGSPAN_SWARM_EVIDENCE` to an existing directory to keep the casts.
To check a particular build, set `LANGSPAN_LIVE_BINARY` to its executable.
The test prints the SHA-256 of the copy it runs.
The [Linux and WSL verification issue](https://github.com/Langspan/LangSpan.dev/issues/1280)
tracks repeat runs on those platforms.
