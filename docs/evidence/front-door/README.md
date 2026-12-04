# `langspan` as the front door: terminal captures

Captures of bare `langspan` in a real terminal for issue #1144, slice 1 of
[ADR 0063](../../adr/0063-start-a-crew-from-langspan.md). They show what the
terminal drew, not what anyone did next.

## How they were made

On macOS 27.2 (arm64), 3 December 2026, with tmux 3.8 and a debug build of
this branch's working tree:

```sh
cargo build
sh docs/evidence/front-door/capture.sh "$PWD/target/debug/langspan" docs/evidence/front-door
```

[`capture.sh`](capture.sh) makes two temporary homes under `/tmp`, runs each
command in a detached tmux pane of 100 × 30 with a clean environment
(`env -i`, `TERM=xterm-256color`, `COLORTERM=truecolor`), waits for the text
named below, and saves `tmux capture-pane -p` (`.txt`) and
`tmux capture-pane -p -e` (`.ansi`, with colour). The pane starts in the
temporary folder, which is not a Git checkout, so the guide has no connection
step to wait on. Every run passes `--home` with the temporary home.

| Capture | Command and home | What it shows |
| --- | --- | --- |
| `1-install.txt` | `langspan install --hosts claude-code --apply` | Claude Code's settings written for this home: the home counts as set up. |
| `1-set-up-home-opens-the-interface` | `langspan` | The terminal interface opens directly, with no guide. No coordinator runs, so the header and the home screen say so. The header reads `LangSpan`, not `LangSpan Live`. |
| `2-set-up-home-no-animation` | `LANGSPAN_NO_ANIMATION=1 langspan` | The same screen, still. Its text matches capture 1. |
| `3a-fresh-home-guide-choose-agents` | `LANGSPAN_AUTOSTART=off langspan`, fresh home | The setup guide's first step. |
| `3b-fresh-home-guide-review` | Enter | The review step. |
| `3c-fresh-home-lands-in-the-interface` | Enter (apply) | The guide applies the settings and opens the terminal interface, without the "Open LangSpan / More actions / Done" menu. |
| `4-set-up-home-with-a-coordinator` | `langspan daemon` for the home's state directory, then `LANGSPAN_NO_ANIMATION=1 langspan` | With current data the header says `● up to date`, a freshness state, where it used to say `● live`. |

## Limits

- The homes are synthetic: no agent ran, so the interface shows no sessions.
- The small-terminal path (the plain guide, which asks y/N before opening the
  interface), the Claude Code plugin case and the not-set-up cases (a stale
  install, another coordinator's settings, the plugin set to `false`) are
  covered by `tests/setup/guide.rs` on a pseudo-terminal, not captured here.
- Nobody unfamiliar with the flow has used it; the
  [native terminal review](../native-terminal/README.md) still decides that.
