# Independent review of the native pilot

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

A reader can reconstruct a retained source patch from the original public Git tree. From the repository root, pass the task, public patch and recorded SHA-256. The replay requires macOS, Python 3.12+, the same installed offline Rust 1.100 toolchain and registry dependencies as the pilot, and a writable temporary directory for a cold build. For example:

```sh
python3 -IB benchmarks/skills/history/participant_replay.py terminal \
  benchmarks/skills/history/native-patches/terminal-claude-baseline-2.patch \
  b111f74f1374662e4538a78beab0f35fa68f61ada09abd20264c7c70adfcb300
```

The controller checks the patch digest, exports the original Git tree with no history or target directory, applies the diff, builds offline and runs the resulting binary with the protected observer outside its sandbox. The grading executable gets a fixed six-variable environment, writes only to scratch and cannot execute a child shell or read the research checkout. The four initial public patches changed `src/cli/live.rs` and, in one case, Cargo dependency declarations. Separate inspection found no account identifiers, private absolute paths, credentials or host transcripts in those patches. The earlier 594 KB diff of one workspace contained a participant-generated Cargo target. It was excluded; the published source diff is 4,114 bytes.

## Claims checked against the mechanics

- A runtime pass, successful model completion and a participant-run Rust check are distinct observations. Host budget exhaustion can leave a changed and independently passing tree without a submitted result. A Cargo command in tool input alone cannot establish that any tests passed. Preserve successful exit, a nonzero completed test count and its place relative to the last source edit wherever the transcript supports it.
- In the timed-out first Claude terminal baseline, eight distinct assistant messages reported 73,873 tokens in their last available usage snapshots. There was no terminal cost or total-usage report. The second baseline's message subtotal was 57,314 tokens while its final provider total was 58,629. This comparison shows why the former is a partial observation. A missing USD total cannot be priced from these token subtotals.
- The final candidate launcher clears the controller's inherited environment before invoking the binary. A synthetic environment marker was absent. Filesystem restrictions alone do not remove exported environment variables.
- The terminal emulator had to answer a cursor-position query, drain output while the application handled q, and isolate the ordinary quit control from kernel hangup signaling. Earlier attempts that could not exercise normal quit did not qualify the oracle. The corrected known-fix control exited normally under confinement on both paths.
- Before any performance enrollment, the public contract and protected status observer were aligned on the exact wire fields. A mutated output that preserved the right active IDs, response size and all counts but emptied every active lease record now fails. The historical fixed source still passes. These controls establish the observer's behavior for the exercised cases. Public availability of the historical changes precludes a claim that model training could not include the fix.

## Reconstructed participant outcomes

The [replay ledger](participant-replay-results.jsonl) includes every attempt to reproduce the completed Claude terminal baseline and both Codex performance artifacts, and the second interrupted Codex terminal artifact. The Claude patch compiled from a clean archive in 46.82 seconds on the short local path. All three pairs returned exit 101 after the terminal master closed and zero on ordinary quit. The first pair determines the replay score. The Codex terminal patch also built. In both replay pairs its hangup exited 101 while ordinary quit exited zero. Both performance patches compiled from clean original sources and passed all held-out cases, including the contents of active lease records. The native turn limits still apply to their delivery disposition. No model calls were made for these replays.

The first independent Claude build took 405.42 seconds and did not see the first hangup frame; ordinary quit passed. Its generated socket pathname was 107 bytes, exceeding Darwin's 104-byte path storage. A separate grader reproduced the long/short state path discrepancy on the same compiled executable. The next attempt stopped before compilation when a shared build helper's signature changed. The public replayer now implements its own cold build and always uses a short runtime-state path, independently of the build location.

The frozen hangup case exercises disappearance of a terminal device attached to standard input and output, in a session without a controlling terminal. A program that requires opening `/dev/tty` may exit before a first frame in this case. Treat the missing frame as unknown. A secondary observer (`terminal_context.py`) separately tested the released controls with and without a controlling terminal, including a controlling terminal with SIGHUP ignored. In this run the historical release returned 101 in all three cases; the later release returned zero in all three. Earlier historical runs hit a five-second hangup deadline. Both outcomes fail the zero-exit check, but only the latter demonstrates that the process remained alive through the deadline. See the [secondary control observations](terminal-context-results.jsonl).
