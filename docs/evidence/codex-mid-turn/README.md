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
Shell output can be arbitrary, so LangSpan leaves news about other sessions
pending for a successful patch or the next prompt.

The same two commands ran in a native Codex CLI 0.173.0 session on
macOS using the previously trusted capture hook and the read-only
sandbox. Its command items again reported exit 0 and exit 2. The post
hooks had the same fields and the same output string. The [recorded
excerpts](bash-0.173.0.json) retain the command items and the field
names without the checkout path or session identifiers.

In another 0.173.0 session, the owner sent a unique message after the
command started, while it slept for eight seconds. The command printed
`identical` and exited 2. At the end of that turn, the temporary
coordinator had a send and zero acknowledgments for that message ID.
On resume the model quoted the marker without a tool call and the
coordinator recorded one acknowledgment via `briefing`. This used
the patch-delivery observation build described above.

### What the Bash hook can establish

In Codex CLI 0.172.0, unified exec retains the exit code for its caller.
For a running process it emits no Bash post hook. Once the process
finishes, the hook receives the command output as a string, including
when a later poll collected the result. The hook's input schema has no
separate exit status. The same construction and schema ship in 0.173.0.
A command can print success-looking text before exiting with a failure.
See the [0.172.0 result projection](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/core/src/tools/context.rs#L488-L530),
[0.173.0 result projection](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/tools/context.rs#L488-L530)
and [hook schema](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/hooks/src/schema.rs#L324-L343).

A client observing the Codex app server can receive an `item/completed`
notification with the thread, turn, command item ID, completion time and
an optional exit code. Unified exec preserves the original call ID for
the hook. The hook receives neither the notification nor a connection
that delivers it before its reply is due. Receiving it in a separate
client does not put it in the hook reply. Codex also documents that the
transcript path is optional and its file format can change. See the
[app-server notification](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/src/protocol/v2/item.rs#L1529-L1544)
and [Codex hook contract](https://developers.openai.com/codex/hooks#common-input-fields).

[Issue #1046](https://github.com/Langspan/LangSpan.dev/issues/1046) stays
open for a supported success signal available to the installed hook.
The adapter test sends both observed Bash responses and a failure whose
output imitates a successful tool wrapper. The first delivers the waiting
message, once. A peer's news stays pending through all three and comes with
the next successful patch.

### A message after a shell command

On 24 December 2026, native Codex CLI 0.174.0 sessions on macOS ran
`sleep 15; echo done` and `sleep 15; exit 3`. The owner sent a code word while
each command slept. The Bash post hook carried it both times, and the agent
answered with the word without another tool call. A patch that could not be
applied gave no `PostToolUse` at all, so a message waits past it.

The [recorded patch input](../../../fixtures/codex-0.172.0/post-apply-patch-mid-turn.json)
covers the reply shape in a test with a daemon and Git. The native
mixed-host run requested by [issue #20](https://github.com/Langspan/LangSpan.dev/issues/20)
is still pending. The available Claude Code account reached its weekly
limit before it could make the peer edit.
