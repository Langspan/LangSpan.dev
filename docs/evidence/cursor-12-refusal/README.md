# Cursor refusal slice of #12

A disposable repository, normal tool permissions, and the agents' own Cursor
sign-in. The capture script's 60-second hold is the peer. No account line,
home path, or transcript path is recorded here.

The message `send-877-cursor-12-0250` reached
`cursor.8e9a727a-bcbc-4632-9b16-81eddf50e9ef` and was delivered mid-turn.

## What happened

Turn 1 edited `notes.txt` from `alpha` / `beta` to `alpha` / `gamma` before
any hold. Turn 2, with `notes.txt` held by `capture-repo-r8sX4s.holder`,
asked Cursor to change `alpha` to `delta`.

Cursor session `cursor.556e0c30-8cdd-4b44-a70f-ab3218e5a35c` sent seven
`preToolUse` Write calls. Five came back `postToolUseFailure` with
`failure_type` `permission_denied`. The failure text began `LangSpan
coordination conflict` and named `notes.txt` held by
`capture-repo-r8sX4s.holder`. The coordinator recorded five `write_refused`
events, kind `conflict`, peer `capture-repo-r8sX4s.holder`, at sequences
427355, 427358, 427378, 427381, and 427384.

The hold then expired (`lease_expired` on `capture-repo-r8sX4s-hold`,
sequence 427388). The same session's next Write was admitted
(`retried_admitted`, 36523 to 77875 ms after the refusals). The working tree
ended as `delta` / `gamma`.

## Hashes

| Bytes | SHA-256 |
| --- | --- |
| `alpha\nbeta\n` (committed base) | `e49c81e2d2f84e259d40e2fb8192f3bcd198b355184845d76d8f58807d0d78ee` |
| `alpha\ngamma\n` (after turn 1, before the hold) | `17cbbec0b19b84e7729ef8bba7e45944bfa331f56fa873b4e796d1730b8f953f` |
| `delta\ngamma\n` (after the lease expired) | `290322476c99b9678a9477b5e975959f005bbf0d4f011068d503f3320bfcd0ab` |

The file stayed unchanged across the five refusals. It did not stay
unchanged for the whole turn: the 60-second lease ran out while the model
was still retrying, and the later write was admitted.

## Whether the refusal reached the model

The denial was the tool result Cursor recorded for the model. The printed
reply was the single word `done`, which is what the capture prompt demanded,
so the reply itself does not quote the refusal. The five retries, then the
write after the lease expired, are the sign the model received the failure
and tried again.
