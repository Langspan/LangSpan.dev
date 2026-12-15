# Ember in the terminal

Captures of Ember, the deep-red pixel ant that replaces the pixel logo
([ADR 0063](../../adr/0063-start-a-crew-from-langspan.md) item 20), on the
terminal interface's home screen and in the setup guide's header. Issue #1150,
slice 6 of epic #1142.

## How they were made

The captures use a debug build on macOS arm64 and a private tmux server
with an empty configuration. For the split capture, run the script from a
checkout where Claude Code already opens its welcome screen.

```sh
cargo build --locked --bin langspan
sh docs/evidence/ember-terminal/capture.sh \
  "${CARGO_TARGET_DIR:-target}/debug/langspan" "$(mktemp -d)"
```

[`capture.sh`](capture.sh) runs each screen with `env -i`, so only the
variables it names reach the binary:

| Name | Terminal | Variables |
| --- | --- | --- |
| `*-colour` | 100 × 30 and 40 × 30 | `TERM=xterm-256color COLORTERM=truecolor` |
| `*-still` | 100 × 30 and 40 × 30 | the same, with `LANGSPAN_NO_ANIMATION=1` |
| `*-no-color` | 100 × 30 and 40 × 30 | `TERM=xterm-256color NO_COLOR=1` |
| `*-no-color-still` | 100 × 30 and 40 × 30 | `NO_COLOR=1 LANGSPAN_NO_ANIMATION=1` |
| `setup-58x24-short`, `setup-40x30-dumb` | 58 × 24 and 40 × 30 | `NO_COLOR=1`, with `TERM=dumb` for the text-only guide |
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

## Setup fallbacks and monochrome

At `186e1b63`, compact and text-only setup headers omitted the state.
Compare the [compact baseline](captures/setup-58x24-short-before.txt) with
the [compact header](captures/setup-58x24-short.txt), and the
[text-only baseline](captures/setup-40x30-dumb-before.txt) with the
[text-only header](captures/setup-40x30-dumb.txt). Both now say `Resting`
before the first question. The follow-up setup and home captures use tmux
3.8 in an empty Git repository with a temporary home. They omit empty rows
below the last line of output. The four `*-no-color-still` captures
complete the colour and motion combinations for home and setup.

The [pose tests](https://github.com/Langspan/LangSpan.dev/blob/007094e866191182577a6050c1927d130de12f7b/src/cli/live/tests.rs) check the five state words,
antenna colours, raised sign, blink and shipped hop. The
[control pane capture](../swarm-control-pane/captures/control-pane-120x40-waiting.txt)
shows the waiting sign beside three unobstructed lanes. Its
[capture notes](../swarm-control-pane/README.md) identify the replayed
permission request.
