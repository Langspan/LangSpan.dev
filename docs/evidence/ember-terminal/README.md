# Ember in the terminal

Captures of Ember, the deep-red pixel ant that replaces the pixel logo
([ADR 0063](../../adr/0063-start-a-crew-from-langspan.md) item 20), on the
terminal interface's home screen and in the setup guide's header. Issue #1150,
slice 6 of epic #1142.

## How they were made

On macOS arm64, tmux 3.x on a private server (`tmux -L ember-evidence`, no
configuration file), the debug build of this tree, a fresh empty home and
state directory per run:

```sh
export CARGO_TARGET_DIR=/Volumes/Data/claude-remote/lsd/tmp/ember-target
cargo build --locked --bin langspan
sh docs/evidence/ember-terminal/capture.sh \
  "$CARGO_TARGET_DIR/debug/langspan" docs/evidence/ember-terminal/captures
```

[`capture.sh`](capture.sh) runs each screen with `env -i`, so only the
variables it names reach the binary:

| Name | Terminal | Variables |
| --- | --- | --- |
| `*-colour` | 100 × 30 and 40 × 30 | `TERM=xterm-256color COLORTERM=truecolor` |
| `*-still` | 100 × 30 and 40 × 30 | the same, with `LANGSPAN_NO_ANIMATION=1` |
| `*-no-color` | 100 × 30 and 40 × 30 | `TERM=xterm-256color NO_COLOR=1` |
| `home-motion.frameN` | 100 × 30, 12 s | colour, motion on: every distinct frame, sampled every 40 ms |
| `home-motion-still.frameN` | 100 × 30, 12 s | colour, `LANGSPAN_NO_ANIMATION=1` |
| `beside-claude-code.{left,right}` | 160 × 30, split | a real Claude Code session (left), the interface (right) |

`home-*` is `langspan live --state-dir EMPTY`; `setup-*` is
`langspan setup --interactive --home EMPTY`. `.ansi` files keep the colours
(`tmux capture-pane -e`; view with `cat`), and `.txt` files are the plain
text.

No coordinator runs for the empty state directory, so the home screen says
the coordinator is not reachable. That is the home Ember appears on: a
coordinator on a fresh home lists the agents not yet set up, and that
overview replaces the home.

## What they show

- Ember in side view: a body with a waist, a bar eye, six stub legs and two
  antennae, with `Resting` beside it in words on both screens and at both
  widths. At 40 columns the words go under Ember.
- Colour: the body is `38;2;136;16;40`, the tips the dim grey
  `38;2;110;110;118`. With `NO_COLOR` the captures hold no colour codes, only
  bold: Ember is the same shape in the terminal's text colour, and the word
  carries the state.
- Motion: `frames.txt` counts the distinct frames. The first frame of each
  run is the screen before the first answer from the state directory. With
  motion on, frames 3, 5 and 7 of `home-motion` close Ember's eye and frames
  2, 4, 6 and 8 open it again: three blinks in 12 seconds, and nothing else
  on the screen changed. With `LANGSPAN_NO_ANIMATION=1`, `home-motion-still`
  has no frame after the second.
- `beside-claude-code`: Claude Code's own mascot in its welcome block, left,
  and Ember on the interface's home, right, in the same terminal.

## Not shown here

The run view's corner presence, the bridge pose, and the forming, working,
shipped and waiting tips appear once slice 2's control pane draws them (#1146).
Their poses and words are tested in `src/cli/live/tests.rs`
(`ember_poses`). The website, favicon and docs are the second part of
slice 6.
