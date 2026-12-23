# Native historical pilot

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

Six autonomous CLI sessions worked on actual Rust snapshots. Each changed source that an independent build compiled. One host turn finished normally. Its candidate failed the terminal hangup check. Four Codex sessions stopped at 30 observed tool starts and one Claude session stopped at 240 seconds. Two of those interrupted Codex sessions produced status implementations that passed every held-out check. Neither met the preregistered delivery requirement of a finished host turn.

| Screen | Native CLI | Assigned | Finished | Passing candidate | Failing candidate | Inconclusive candidate | Delivered |
|---|---|---:|---:|---:|---:|---:|---:|
| Terminal, primary | Codex | 2 | 0 | 0 | 2 | 0 | 0 |
| Terminal, primary | Claude Code | 2 | 1 | 0 | 1 | 1 | 0 |
| Status, exploratory | Codex | 2 | 0 | 2 | 0 | 0 | 0 |

Both interrupted Codex terminal candidates and the completed Claude candidate exited 101 on hangup and 0 on ordinary quit. The remaining Claude candidate passed quit. Its frozen hangup check never observed the initial frame, so it could not establish the response to a subsequent disconnect. The descriptor-hangup case starts a new session with PTY file descriptors but without assigning a controlling terminal. A candidate that checks /dev/tty can exit before the first frame in this setup. The released pre-fix and fixed binaries and the original debug source were measured separately. The pre-fix release timed out in one observation and exited nonzero in another. A nonzero exit and a busy process are distinct outcomes.

Both status candidates preserved active records, their fields, counts by owner and zero appended events across five input histories. On the largest case they each returned one active record in 639 bytes, after 512 closed admissions. The original returned 513 records in 74,997 bytes. A second reviewer reproduced both status results and two negative terminal results using the public patches and clean targets.

## Verification, costs and stopping

No assigned native transcript contained a positive Rust test count. The completed Claude terminal transcript did show a successful dev-profile build inside a longer shell call. Independent builds and runtime checks supply the candidate grades above. A grader receiving no expected frame records the missing observation. Four simultaneous cold grading attempts hit a 420-second timeout under shared load. Their replacement builds used pristine controller-owned dependency products, verified source reconstruction, clean first-party crates and bounded concurrency. No provider attempt was repeated.

The six assigned sessions recorded 134 native tool starts and 1,231 seconds of cumulative CLI time. Sessions overlapped. That sum is neither team elapsed time nor developer effort. Complete usage exists for one finished Claude turn (58,629 tokens, USD 0.0527657). The interrupted Claude turn exposed at least 73,873 tokens across eight distinct message IDs, without a final token total or dollar amount. The four interrupted Codex runs supplied no final usage total or price. The separate successful Claude enrollment control cost USD 0.0112447. One earlier local authentication failure reported zero tokens and zero cost. These figures cannot support a complete cost per accepted artifact.

The completed Claude candidate provided the required baseline miss. The missing dollar report on its other trial triggered the frozen stop on further Claude calls. Both primary Codex turns reached the tool ceiling; neither supplied a completed baseline miss. The two status trials were an explicitly exploratory follow-up selected after seeing the terminal results. Neither satisfied the intervention enrollment rule. Zero skill, injected-evidence or independent-checkpoint cells ran. Their comparative effect is unknown.

## Native TUI mechanics

One additional Codex CLI ran interactively on a real controlling PTY with one initial task and no operator hints. The TUI rendered 182,559 terminal bytes and produced no source patch. At the observed tool ceiling, the controller interrupted it. The journals later contained 16 main-session and 19 subagent calls. A review subagent appeared despite the disable option. The last retained cumulative token totals were 689,663 for the parent and 547,797 for the child. Hierarchical usage may overlap. The largest individually observed total is a lower bound. The process group was terminated and reaped, and subsequent checks found no open handles on the two specific journals or the study session database. This mechanics trial is excluded from the paired counts.

## Limits and reproduction

Codex encountered a reproducible Cargo dep-info permission error. It persisted with an empty target and vendored dependencies. In a model-free calibration, denying the data volume by itself reproduced the failure, while other tested path restrictions in isolation allowed the historical core check. This confounds completion times and verification behavior. Both assigned status trials kept the same original environment. In a separate model-free check, a dedicated temporary volume with vendored dependencies let the same native Codex shell run one historical Rust test successfully. The shell still denied a protected sibling read, sibling write and loopback network connection. The control used a different runner layout from the enrolled trials. Its result does not repair those observations or establish a treatment benefit. The reproducible control is `native_cargo_control.py`.

The private grading environment passed a benign sentinel check: the candidate received exactly HOME, TMPDIR, PATH, LANG, TERM and LANGSPAN_AUTOSTART. Its runtime could execute only the graded binary and could write only to scratch. Earlier controls with trusted reference binaries inherited the controller environment. An in-flight source build under the earlier launcher was stopped before evaluating its candidate. Re-running the original and fixed controls under the hardened launcher confirmed the positive and negative cases. Unknown rule coverage is null in the ledger.

The frozen plan is in [native-protocol.md](native-protocol.md). [native-results.jsonl](native-results.jsonl) retains all six assigned rows and the separately labeled PTY row. [native-controls.json](native-controls.json) records the runtime and enrollment controls. [native-patches](native-patches) contains the six source patches, with hashes in the ledger. Use `participant_replay.py` and its [independent receipts](participant-replay-results.jsonl) to reproduce published candidates without access to host sessions or user credentials.
