# Independent review of the native pilot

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
