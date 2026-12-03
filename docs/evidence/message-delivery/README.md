# Hook output and message delivery

On 2 December 2026, a disposable coordinator and the real Codex hook
executable ran on macOS arm64. A shell supplied synthetic Codex events.
Two sessions, `codex.alpha` and `codex.beta`, were eligible for a handoff.

| Build | Alpha's first hook, with read-only stdout | Status after failure | Next writable prompts | Writable control |
| --- | --- | --- | --- | --- |
| Published 0.37.0 | Exit 0 | Done, acknowledged for alpha | Both omitted the message | Only beta received it |
| Trunk `80a7dc7f` with the output-receipt change | Exit 1, bad file descriptor | Pending, offered to alpha, zero acknowledgements | Beta omitted it. Alpha wrote it and the coordinator acknowledged it for alpha | Only beta wrote it, with one acknowledgement for beta |

[Observed hook output, statuses and coordinator events](observed.json).
The coordinator confirmed the successful write to the hook's stdout. This
run did not include a model or a Codex process reading those bytes.

To repeat the handoff check, pass the absolute path to the binary and a
writable directory with a short path for Unix sockets. The script requires
`jq`, prints the trial directory and keeps the replies, statuses and event
log there.

```sh
sh docs/evidence/message-delivery/replay.sh "$LANGSPAN_BIN" /tmp
```

The [message integration tests](../../../tests/messages/output.rs) also
run the real coordinator and hook executable. One closes the briefing
socket after SQLite records the offer and before the client reads a byte.
After a coordinator restart, the two broadcast recipients each write the
message once. The test checks both acknowledgement events in sequence.
Other cases exercise a targeted message on a read-only descriptor,
concurrent prompts, a repeated numbered prompt and a handoff after
restart. All 38 tests in `cargo test --locked --test messages` passed.
