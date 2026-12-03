# Engineering standard

The design principles LangSpan's code follows, and the check that enforces
each one. [Engineering practice](engineering.md) owns the commands and the
workflow; this page says what each principle means here and how CI holds it.

## The six review groups

Every principle requires an enforcement mechanism, an acceptance test, or an explanation of the judgment a person must make.

1. **Product experience** uses the [twelve named principles](#engineering-and-product-principles) to review what developers can see, understand and do during coordination.
2. **Systems correctness** covers safety, liveness, consistency and invariants. State the forbidden outcome, conditions for progress and authoritative transition. Exercise concurrency, ordering, identity, retries and recovery. Retain counterexamples and proof bounds.
3. **Engineering assurance** uses the [nine review practices](engineering.md#reviewing-agent-changes) to match verification to risk, preserve independent judgment and bind evidence to the candidate.
4. **Ambitious execution** uses the [seven practices below](#ambitious-goals-and-empirical-verification) to challenge assumed limits and verify measurable gains.
5. **Interface design** applies the [terminal experience standards](#product-experience-standards), including TUI-first, keyboard-first and attention-first. Verify the task in a real terminal.
6. **Product communication** applies [Stop → Stay → Feel → Finish → Send](#product-communication) to demonstrations, field notes and release stories. Give readers evidence they can inspect and share.

## Ambitious goals and empirical verification

Pursue ambitious outcomes through the simplest correct implementation. Give a change one measurable objective. Keep its implementation surgical and preserve the existing assurance requirements. Use the [LangSpan stretch targets](engineering.md#stretch-targets) to choose an outcome.

| Principle | Mandatory agent behavior | Acceptance criterion |
| --- | --- | --- |
| Ambitious objectives | Challenge an assumed limit. For slow admission, investigate whether a whole round trip can be removed. | Convention: a reviewer judges whether the outcome matters to users. Record baseline, stretch target and the assumption under test. |
| Hill climbing | Establish a baseline, experiment, measure, retain improvements and repeat. | For hook latency, alternate builds with `benchmarks/hot-path/bench.py`. Retain unsuccessful runs. Recheck improvements under the same load. |
| Empirical verification | Specify success before work begins. Give an independent person an executable check on named inputs and a specific tree. | Convention: a reviewer judges whether the measure represents the objective. Have them reproduce the result with counts, failures and environment. |
| Adversarial verification | Ask an independent agent to disprove the conclusion, break an invariant or find a counterexample. | Convention: independence and the relevance of the challenge require review. Record the attempted counterexample, executable check or argument and remaining gap. |
| Research persistence | Preserve a failed hypothesis and try a fundamentally different method within authorized time and resources. | Convention: a reviewer judges whether the alternative tests a different explanation. Record the failed method, alternative and stopping condition. Respect the budget. |
| First-principles investigation | Start from source, raw measurements, events or reproducible failures. Trace a delivery claim to its check, tree and release. | Convention: provenance requires review. Retain the reproducer or ledger and demonstrate how another person reconstructs a result. |
| Constraint preservation | Define correctness, security and required functionality before optimizing. | Run the same applicable contracts, denied operations and recovery cases on both revisions. Use `tests/protocol.rs` for wire contracts. Reject gains obtained by weakening checks or dropping supported behavior. |

### Lauren’s four engineering prompts

Apply a prompt to a scoped, authorized objective. The earlier repository-wide [code reduction proposal](https://github.com/Langspan/LangSpan.dev/issues/763) was closed. A local equivalence experiment still needs a named contract and a baseline.

- **Make this 100× faster.** Profile the complete execution path, from host invocation to observable result. Challenge the architecture before tuning functions. Retain comparable before-and-after samples with p50, p95 and p99 latency, including timeouts.
- **Delete half the codebase without breaking anything.** Find redundant abstractions, duplicated implementations and unnecessary state. Count production code consistently. Demonstrate behavioral equivalence with contract tests, native-host tests and security-boundary checks.
- **Turn every bug we’ve ever fixed into a property test.** Mine historical issues, commits, rollbacks and CI failures. Generalize each reproducible defect into an invariant where possible. Demonstrate failure on the defective revision or an equivalent injected fault. When generalization fails, retain the regression and explain its scope.
- **Find all implicit invariants. Formally prove them or find counterexamples.** Investigate assumptions about concurrency, ordering, identity, state transitions, retries and recovery. Supply formal arguments, bounded model checks or property tests as appropriate. Retain counterexamples. State the proven domain, explored bounds and unresolved cases.

### Product communication

Tuan Le’s **Stop → Stay → Feel → Finish → Send** gives a product story five jobs. Apply it to a recorded checkout conflict:

- **Stop** earns attention with a recognizable situation and a meaningful change. Open where the second worker encounters a held file.
- **Stay** gives a reason to continue. Show who holds the file, who needs it and the question the run will answer.
- **Feel** makes the consequence concrete. Show the interrupted task and the options available to the developer.
- **Finish** resolves the opening question. Show the retry, ref update and check result, or the actual point where the attempt stopped.
- **Send** makes the result useful to a teammate. Give them a one-sentence takeaway and a privacy-safe recording, command or evidence link they can verify.

A reviewer checks whether a new viewer can explain what happened, why it mattered and which evidence supports the ending. Label simulated inputs. [Tuan Le’s original framework](https://x.com/tuanle/status/2127094045239566601).

## Verification integrity

The implementing agent cannot decide alone what counts as correct. Before a rewrite, record the baseline revision, supported behavior, workloads and acceptance criteria. The objective is to make a substantial rewrite independently verifiable while people concentrate on the contracts and remaining risks.

| Principle | What to do and what the reviewer checks | Evidence to inspect |
| --- | --- | --- |
| Independent test oracle | Derive expected results from a reviewed contract, retained observations or a separately implemented reference. Record who established the expectation and at which revision. | Convention: a reviewer traces the expectation to a source independent of the candidate. |
| Characterization testing | Capture externally visible results on the unchanged revision before refactoring or optimizing. Identify known defects separately so a recorded bug cannot silently become a requirement. | Replay the recorded baseline with `crates/langspan-core/tests/replay.rs` for core state changes. |
| Differential testing | Replay identical inputs, clocks, seeds and schedules against baseline and candidate. Retain both outputs and explain each difference before acceptance. | Compare ordered decisions using `crates/langspan-core/tests/decision_golden.rs`. |
| Property-based testing | Generate inputs and interleavings for a stated invariant. Record the generator, seed, schedule bound, case count and minimized counterexample so someone else can replay it. | Replay minimized inputs with their original generator in `tests/parser_properties.rs` for parser changes. |
| Mutation testing | Inject a representative wrong decision or state transition. Confirm that the intended assertion fails for that defect. Record surviving and equivalent mutants separately. | Convention: a reviewer checks the mutant changes the intended behavior and reproduces the failing assertion. |
| Test integrity | Preserve assertions, cases, expected values, failure reporting and the set of checks that actually run. Reject changes that weaken or suppress a check to turn a failing result green. | Convention: a reviewer checks disputed assertion changes against the authorized contract and the old failing input. |
| Oracle independence | Identify shared parsers, transition code and assumptions. Two agreeing implementations can share a defect. Challenge agreement with a hand-derived vector or independently observed outcome. | Convention: a reviewer traces common dependencies and chooses an observation outside them. |
| Continuous regression detection | Compare successive candidate trees with retained correctness and performance baselines under the same conditions. Keep failures, timeouts and sample counts alongside timing distributions. | For storage correctness, rerun `tests/store_invariants.rs` alongside the retained workload. |
| Disposable implementations | Discard a candidate that misses correctness, performance or complexity criteria after the agreed budget. Keep its evidence and counterexamples for the next attempt. | Convention: the reviewer weighs complexity against the stated budget and inspects the recorded rejection. |
| Protected acceptance criteria | Version behavioral contracts and their reference evidence. While LangSpan has one maintainer, the owner can authorize an intentional change to either. Record the affected revision and the intended difference. | Convention: the owner judges whether the new behavior is intended. Separate GitHub reviewer approval is a future step once another maintainer is available. |

For a large rewrite, aim to exercise millions of relevant inputs and schedules within the authorized budget. Report actual counts, bounds and coverage. Retain every distinct counterexample and its replay input. Track defects that escape to integration or release alongside the versions and workloads examined. Accept a candidate when it meets the frozen contract and demonstrates the intended improvement.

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
