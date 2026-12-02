# A Codex patch delivers news during the turn

On 2 December 2026, a native Codex CLI 0.172.0 session on macOS received
LangSpan's `PostToolUse` context after a successful `apply_patch`. A
second Codex session worked in the same temporary Git checkout. Both used
an observation build with mid-turn news enabled for patches. The
[recorded excerpts](observed.json) preserve the completed tool items, two
hook replies, the receiver's answers and the coordinator's message events.
The temporary checkout path is replaced with `CHECKOUT`.

## A peer edits during the turn

The receiver ran a shell loop waiting for `peer-ready.txt`. The peer
created it and `peach-ledger.txt` in one patch. The receiver then added
`report.txt`. Its single patch completed, and the model quoted the
additional context naming both peer files in its answer that turn.
This run shows receipt. The receiver had already planned its own edit.

## A directed message changes the next edit

During another receiver's eight-second sleep, the owner sent a message
naming the fruit `kumquat`. The receiver added `receipt.txt` containing
`pending`. That patch's hook reply carried the message. The receiver
changed the file to `kumquat` with one more patch, then read it back.
The coordinator recorded one send and one acknowledgment for the same
message ID, with delivery `mid_turn`. The receiver transcript contains the message in the mid-turn context.
Neither briefing at resume contains the message. The model also reported
that the new prompt briefing contained only session and file updates. The run shows a prompted response to the message and a changed
file in this checkout.

## Shell completion

In a separate native session, `printf identical` exited 0 and
`printf identical; exit 2` exited 2. The Codex session stream
distinguished the outcomes. Both Bash post hooks supplied the same
`tool_response`, the text `identical`, with no exit-code field.
Shell output can be arbitrary, so LangSpan leaves news pending for a
successful patch or the next prompt.

The [recorded patch input](../../../fixtures/codex-0.172.0/post-apply-patch-mid-turn.json)
covers the reply shape in a test with a daemon and Git. The native
mixed-host run requested by [issue #20](https://github.com/Langspan/LangSpan.dev/issues/20)
is still pending. The available Claude Code account reached its weekly
limit before it could make the peer edit.
