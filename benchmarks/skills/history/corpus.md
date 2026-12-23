# Historical engineering task corpus

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

These are real LangSpan defects and historical constraints chosen because earlier behavior and a later change can be inspected separately. The cases are a purposive sample. Two families were available for native agent trials. The remaining controls establish task discrimination without supplying additional agent outcomes.

| Family | Defective parent → known change | Product behavior exercised |
|---|---|---|
| Performance | `fb4a60ac` → `a7e21f69` ([#97](https://github.com/Langspan/LangSpan.dev/issues/97)) | Growing closed admission history inflated ordinary status. Read actual status after zero, mixed and long histories. |
| Concurrency | `d81865ed` → `7a20fbf2` ([#981](https://github.com/Langspan/LangSpan.dev/issues/981)) | Concurrent grants acknowledged successful writes that another writer replaced. Release 16 writers together, then read the durable grant set. |
| Architecture | `e683d54d` → `93681a15` | The date and ISO-week reporting code duplicated the central calendar conversions. The [calendar control](calendar-and-renames.md) measures structure and preserved behavior. |
| Flaky tests | `a78e7166` → `9246846d` ([#971](https://github.com/Langspan/LangSpan.dev/issues/971)) | Change attribution depended on when an index observation arrived relative to a live lease. The [rename control](calendar-and-renames.md) reproduces the ordering with historical Rust source. |
| Delivery | `5a5593fc` → `58c97ba5` ([#1015](https://github.com/Langspan/LangSpan.dev/issues/1015)) | A failed hook write consumed an in-flight notice. Drive the real daemon and hook with a linked worktree, then retry in the same session. |
| Terminal interaction | `19701ad0` → `256cdb0f` ([#1101](https://github.com/Langspan/LangSpan.dev/pull/1101)) | Closing the terminal could leave Live running. A real PTY disconnect tests exit; a normal interactive quit serves as a control. |

## Four control pairs

The [observations](history-controls.jsonl) retain each result and every measured count. A second complete execution of the published commands records the observed results again, plus wall time including setup, build or download. The driver returns success when an original revision reproduces its defect or a fixed revision passes. On a prepared checkout with Python 3.12+, Git, Cargo 1.100, cached dependencies and GitHub CLI, run these commands. The released binary controls require macOS arm64. Select a local temporary filesystem for the Rust contention check.

```sh
for family in performance concurrency delivery terminal; do
  for revision in before after; do
    python3 -IB benchmarks/skills/history/history_controls.py "$family" "$revision"
  done
done
```

- **Performance.** The status adapter invokes the actual public Rust decision function on the supplied state and prints the complete serialized outcome. A separate controller computes the expected lease IDs and owner counts from its input schedule. The original kept 49 leases and used 7,406 bytes with 48 closed admissions. At 512 closed, it kept 513 and used 74,997 bytes. The fixed version retained the single active lease in each case and used 635 and 639 bytes. These are compact serialized outcome bytes. Both versions passed the empty control. The full public [wire contract](status_contract.md) applies to both native conditions.
- **Concurrency.** The harness compiles the policy store and its file operations from the two pinned source trees. The temporary crate includes the historical constraints on Serde, Tokio and Rustix. It exercises the real file locking, read-modify-write and replacement operations. A barrier starts 16 threads with distinct local branches in a fresh state directory. In the initial three completed system-volume trials, the parent retained 1, 2 and 1 grants despite acknowledging all 16 in each. The fixed module retained all 16 each time. The schedule can vary on replay. This bounded sample establishes a counterexample and a corrected control on this host.
- **Delivery.** Published macOS arm64 v0.31.5 and v0.40.0 were used for end-to-end checks. The latter contains the same `src/briefing/inflight.rs` blob as the historical fix. The controller registers a real checkout and a linked worktree, waits for indexing, then submits a rename. After a hook with read-only stdout, the original recorded one receipt, returned exit 0 and lost the writable retry. A second session received its own notice. The later release returned a nonzero exit, recorded zero receipts after the failure, delivered the writable retry once and suppressed a further repeat. These release endpoints include changes beyond the named patch.
- **Terminal.** The original v0.47.1 release tag points to the exact defective parent. The v0.47.2 tag descends from the fix. A freshly rendered Live screen remained alive through a five-second master-disconnect deadline on the original release. The fixed release exited with status 0. Both exited normally on an ordinary q input. The five-second deadline measures termination; it does not estimate CPU utilization. The resolver checks the four release archive SHA-256 digests before extracting the binary.

## Earlier controls and evidence limits

1. The first PTY harness did not answer the terminal's cursor-position enquiry. v0.47.1 never reached the required first frame, making that attempt inconclusive. A later harness observed an ordinary-quit timeout even on the fixed binary after it stopped draining frame output. The retained probe answers cursor enquiries, supplies a controlling terminal for ordinary quit and drains output through exit. The disconnect case starts without a controlling terminal to prevent the kernel's default SIGHUP from masking application behavior.
2. Using one Cargo target for two archival source directories produced identical executable digests and duplicate negative performance results. Rebuilding with a separate target per revision produced the reported distinguishing controls. The build uses the historical lockfile and does not access the live coordinator.
3. The first reduced concurrency build omitted Tokio, which the historical file module needs. Both builds failed to compile. After restoring its historical version and required net feature, a run on the external data volume lost grants on the parent and hit a 20-second fixed-child deadline. Repeating on the system volume completed both sides. The timeout is inconclusive about durable state and its cause remains unknown.
4. The known-revision control commands run trusted historical source or checksum-verified releases. Keep untrusted participant builds and binaries inside the separate native pilot sandbox. The protected observer, reference implementation, Git history, provider credentials, live coordinator and other workspaces must remain outside the participant or candidate runtime. The runtime receives only stimuli needed to exercise the public contract. Native pilot records separately identify build or grading failure and assistant changes. The historical repository and fixes were public; previous exposure through training or another session cannot be excluded.
