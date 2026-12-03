# Engineering standard

The design principles LangSpan's code follows, and the check that enforces
each one. [Engineering practice](engineering.md) owns the commands and the
workflow; this page says what each principle means here and how CI holds it.

## Standards are enforced in CI

A rule that matters has a check: a test, a lint or a script that CI runs. A
rule with no check is listed as a **convention**, with the reason no check
exists, and reviewers hold it. `tests/readme_and_agent_docs.rs` fails when
this page names a script or test file that doesn't exist, or a row names
neither a file nor a convention.

## Principles

| Principle | In this codebase | Check |
| --- | --- | --- |
| DRY | Each rule, formula and wire format has one owner. Interfaces call the same application operations instead of copying them. | Convention: no tool tells one rule's second copy from code that only looks alike, and the frozen protocol shapes repeat on purpose. Golden files (`tests/cli_transcript.rs`) catch two outputs drifting apart. |
| SOLID, adapted to Rust | Modules and traits, not class hierarchies. A port is a trait or a function the pure core takes as an argument; an adapter implements it. A module has one reason to change. | `crates/langspan-core/tests/architecture.rs` keeps the core free of effect adapters. |
| Separation of concerns | The pure core decides; adapters do the I/O, git, the database and external CLIs. A `// layer:` marker names a module's layer in the `langspan` crate. | `crates/langspan-core/tests/architecture.rs`, and the module-dependency ratchet in `scripts/ratchets.py` (no new cycle, no new outward edge). |
| High cohesion, low coupling | A file holds one area; a function does one thing. Splitting is by concern, not by line count. | `scripts/ratchets.py` (file size, function length, module edges), run by `tests/ratchets.rs`. |
| Information hiding | Items are private or `pub(crate)` unless another crate needs them. | The public-surface ratchet in `scripts/ratchets.py`, and the `unreachable_pub` lint in `src/lib.rs`, which fails clippy on a `pub` item that the crate never exports. |
| Design by contract | Input is parsed into typed structures at the edge, with every size bounded first. Wire formats are versioned schemas with golden vectors. | `tests/parser_properties.rs`, `crates/langspan-core/tests/properties.rs`, `tests/command_vectors.rs`, `tests/event_vectors.rs`, `tests/outcome_vectors.rs`, `tests/protocol.rs`. |
| Fail fast | Code driven by input returns an error that says what failed and what to do; it never panics. Stored data that doesn't parse stops the load instead of being reset. | The panic lints in `scripts/check.sh` (`clippy::unwrap_used`, `expect_used`, `panic` and others), and `tests/store.rs`. |
| Least privilege | Unix sockets or loopback only; state files `0600` and directories `0700`; no credentials read or forwarded. | `tests/daemon.rs`, `tests/spool.rs` and `tests/notify.rs` assert the modes; `scripts/test-foreign-home.sh` fails a test that reads the machine's own home. |
| Defense in depth | A safety control denies when it fails, and supply-chain gates overlap: two advisory scanners, a license and source policy, and a content check. | `deny.toml` with `cargo deny`, `cargo audit` with `scripts/advisory-ignores.py`, `scripts/content-check.py`, and zizmor in `.github/workflows/check.yml`. |
| KISS | The least code that solves the problem. | Convention: no tool judges simplicity. The ratchets bound size, not clarity. |
| YAGNI | No abstraction before its second use, no option nobody asked for. | `cargo machete` in `scripts/check.sh` catches unused dependencies; the rest is a convention, because no tool sees an unused option as unused. |

## Engineering and product principles

Use these names in designs and reviews. Every principle needs an enforcement mechanism, an acceptance test, or a reason a person must judge it. The last column gives an acceptance criterion for changes in that area. A linked suite is a place to exercise the criterion. Record which cases actually ran.

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Coyote time | Allow a reasonable timing error, retry or interruption. Replay a timed-out request with its original identity. Keep lease expiry and revocation authoritative. | Drop an acknowledgment and retry. Assert one durable effect. Retry after authority expires and verify that no new write is admitted. Exercise the relevant path alongside `tests/spool.rs`. |
| Hitstop | Give a consequential action a brief, distinct response. When a landing finishes, mark its outcome immediately and keep input and execution responsive during feedback. | Convention: a reviewer must judge whether the feedback is noticeable. Trigger the next action while feedback is visible and verify it starts immediately, including with motion disabled. |
| Impact frame | Break the usual visual pattern for a change that needs attention. Give a refused edit a reason and a next action. Keep routine refreshes quiet. | Convention: a reviewer judges the importance of the interruption. Compare a refusal with a routine refresh in a monochrome terminal and identify which needs intervention. |
| Perceived latency | Reduce elapsed time first. During a remaining wait, show real progress such as the current queue holder or the check that started. | Measure the path with `benchmarks/hot-path/bench.py` where applicable. For a queue or check, hold it open and verify that each displayed transition follows an observed event. |
| Optimistic UI | Acknowledge a reversible request immediately. Distinguish requested, pending and confirmed states. Reserve “landed” for a confirmed ref update. | Delay the reply, then deny the request. Observe the pending state and its correction. Verify that no success is shown before confirmation. Exercise landing outcomes with `tests/landing.rs`. |
| Graceful degradation | Isolate a failed component and identify the protection or information lost. An unavailable coordinator can leave status stale while local reads continue. Keep protected writes subject to their admission policy. | Stop the coordinator, exercise an unaffected operation, check the degraded status and restore the connection. Verify retained observations replay once with `tests/spool.rs`. |
| Progressive disclosure | Show what the user needs for the current decision. In setup, show the proposed change first and let the user inspect the full configuration before applying it. | Exercise both the short path and the detail path in `tests/setup/guide.rs`. Verify that either path still permits cancellation before any write. |
| Information scent | Name a command, screen or action after the user's goal. A developer looking for a blocked edit should be able to find its cause from the words on screen. | Convention: ask a reviewer unfamiliar with the change to find the cause from the entry screen without coaching. Record their first choice and where the wording misled them. |
| Liveness | Show that useful work eventually progresses under stated assumptions. For a landing queue, name the required gate termination, holder release and availability of the coordinator and remote. | Queue two eligible landings. Release the first holder and show the second gets a turn. Exercise expiry separately. Keep the assumptions with the test in `tests/landing.rs`. |
| Deadlock freedom | Identify who holds each resource and what they wait for. Define acquisition order and recovery when a holder exits. | Force two contenders through opposing acquisition attempts and interrupt a holder. Assert completion or an explicit recoverable refusal within the bound. Use `tests/landing.rs` for push-turn changes. |
| Linearizability | Define the instant an operation takes effect between invocation and reply. State what a concurrent reader or retry can observe on either side of that instant. | For message delivery, interleave two claimants and lose a confirmation. Check the history against the documented offer and output-confirmation boundaries in `tests/messages/output.rs`. |
| Vacuous truth | A universal check can pass when it evaluates nothing. Before reporting verification, establish the expected cases and count those that executed. | Select zero tests or omit a required shard. Verify the result is failed or explicitly inconclusive. Check workflow changes against `tests/ci_workflows.rs` and inspect the actual test counts. |

## Product experience standards

Apply these to changes in setup, Live, the CLI and demonstrations. Review the changed path in a real terminal.

- **TUI-first.** Start with the existing terminal flow. Before adding an interface, demonstrate the task the current flow cannot serve and record why extending it would fall short.
- **Keyboard-first.** Complete the task using the keyboard, including back, cancel and recovery. Check focus, a narrow terminal and the return to the shell.
- **Attention-first.** Put a blocked write or a failing gate ahead of routine activity. Seed both and ask a reviewer to find the item that needs action.
- **Causal storytelling.** For one actual refusal or recovery, show what happened, why it mattered, how it resolved and what the user can do next. Label any outcome still unknown.
- **Purposeful motion.** Name the state transition each animation communicates. Omit decorative motion. Try the next action while motion is playing and again with motion disabled. Input must respond immediately in both modes, and the state change must remain legible without animation.
- **Authentic demonstrations.** Record the actual product, build and command. Label replayed or simulated inputs where they appear. A reviewer compares the recording with the retained run before publication.

## What must not be split

These are single on purpose. A change that splits one needs an ADR.

- `decide` and `apply` in `langspan-core` are the only entry points: every
  command is decided by `decide`, and every state change goes through
  `apply`.
- `Event` and `State` are single types. Current state is derived from the
  one event stream, so a second event type would be a second history.
- The store's write path: `commit_with_snapshot` in `src/store.rs` applies
  the events to a copy of the state and writes them in one transaction.
- The frozen protocol shape functions in `src/protocol.rs`
  (`encode_for`, `earlier_shape` and the `without_*` functions). Versions 3
  to 10 answer in their own shape; changing one breaks a client of that
  version.

Convention: no check counts these, because a second entry point can appear
under any name. Reviewers hold it, and the golden vectors above catch a
changed shape.
