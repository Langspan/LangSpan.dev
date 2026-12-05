# Engineering standard

The design principles LangSpan's code follows, and the check that enforces
each one. [Engineering practice](engineering.md) owns the commands and the
workflow; this page says what each principle means here and how CI holds it.

## The review groups

Every principle requires an enforcement mechanism, an acceptance test, or an explanation of the judgment a person must make.

1. **Product experience** uses the [twelve named principles](#engineering-and-product-principles) to review what developers can see, understand and do during coordination.
2. **Systems correctness** covers safety, liveness, consistency and invariants. State the forbidden outcome, conditions for progress and authoritative transition. Exercise concurrency, ordering, identity, retries and recovery. Retain counterexamples and proof bounds.
3. **Engineering assurance** uses the [ten review practices](engineering.md#reviewing-agent-changes) to match verification to risk, preserve independent judgment and bind evidence to the candidate.
4. **Ambitious execution** uses the [practices below](#ambitious-goals-and-empirical-verification) to challenge assumed limits and verify measurable gains.
5. **Interface design** applies the [terminal experience standards](#product-experience-standards), including TUI-first, keyboard-first and attention-first, and the [interaction design principles](#interaction-design). Verify the task in a real terminal.
6. **Product communication** applies [Stop → Stay → Feel → Finish → Send](#product-communication) to demonstrations, field notes and release stories. Give readers evidence they can inspect and share.
7. **Verification integrity** uses the [verification principles](#verification-integrity) so that the agent that writes a change can't also redefine what passes.
8. **Multi-agent execution** uses the [multi-agent principles](#multi-agent-execution) to size, coordinate and finish work that several agents share.
9. **Organic engineering** applies [Lauren Tan's recommendations](#organic-engineering): invest in the codebase and static checks first, and turn every agent mistake into a check instead of a rule.

The [engineering catalog](engineering/catalog.md) gives every principle a stable ID and routes an objective to the skill that carries it out.

## Every failure leaves a permanent defense

The owner set this as LangSpan's core engineering principle on 4 December 2026, from Lauren Tan's talk *All Code Is Slop (Except Mine)* ([SRC-017](engineering/sources.md#registry)):

- Every failure leaves the system permanently more able to prevent that class of failure.
- Every completed task leaves evidence that someone else can check, as [evidence-bound verification](engineering.md#reviewing-agent-changes) and [checker-driven completion](#multi-agent-execution) say.
- Every added agent raises accepted throughput without lowering trust, as [useful parallelism and marginal economics](#multi-agent-execution) measure it.

Put each defense in the lowest layer that can hold it. The layers are Lauren Tan's order of agent trust, which the owner adopted on 4 December 2026. Invest in them in this order. The first two are mandatory: together they make the right change the default one.

1. **The codebase.** API design, architecture and folder structure. A type, a single owner, a restricted API or a removed pattern leaves no way to make the mistake. The codebase is the largest prompt an agent reads, and agents copy what it shows.
2. **Static checks.** Lint rules, type checks and tests. A lint, ratchet, type check, regression test or property test blocks every later change of that class, with a diagnostic that tells the agent how to fix the root cause.
3. **Verification.** Runtime verification with the tools people use to debug, and formal verification such as TLA+ models and Lean proofs. It shows the change works and that the agent understood the intent.
4. **Explanatory text.** Rules, skills and `AGENTS.md`, only for what needs human judgment. It is the weakest layer: agents copy what the code shows, including a workaround that a comment justifies.

Documentation never substitutes for an enforceable constraint. Every agent debugging session ends in a check, or in a change to an API or to the engineering system, never in a new line of rules. Remove a deprecated pattern instead of documenting it. Code comments are blocked except for a short allowlist that a check recognizes ([ADR 0064](adr/0064-block-code-comments-in-favor-of-checks.md)): the defense against a mistake is code, a type, a check with an actionable diagnostic, or a test, never a comment.

Her talk pairs each kind of agent mistake with its defense:

- A boundary violation gets an enforced dependency rule, not an `AGENTS.md` line.
- A race gets a concurrency model that a model checker explores.
- Use of a deprecated API gets the API removed.
- A performance regression gets a performance budget that a check enforces.
- A reintroduced bug gets a regression test or a property test.
- An invalid state gets a type that can't represent it.

When a process is known to be producing the wrong outcome, such as a loop retrying a known failure, a follower that can't succeed or a redundant gate run, stop it at once and report it instead of waiting it out. Stopping it is the first response; the permanent defense is the second.

| Principle | Mandatory agent behavior | Acceptance criterion |
| --- | --- | --- |
| Permanent defense | After a failure, name its class and add a defense in the lowest layer above that can hold it. A rules line is not a defense when a check is feasible. When only a higher layer fits now, record why and open an issue for the stronger defense. | Convention: no tool judges whether a defense covers the class. Record the failure, its class, the layer chosen and the issue for anything weaker. The [worked example](../.agents/skills/regression-elimination/references/permanent-defenses.md) shows the form. |
| Codify verified lessons | Before closing a task, capture what proved useful or failed in the strongest form the evidence supports. Extend an existing defense when it covers the same decision. | Convention: a reviewer judges whether the next person can use the lesson. Give the date, evidence, durable location and related issue, or explicitly say why the lesson adds nothing worth keeping. |

## Organic engineering

Lauren Tan's talk ([SRC-017](engineering/sources.md#registry)) describes an environment in which agents reliably produce high-quality code. The owner adopted all of her recommendations on 4 December 2026. She reports these results for her team: 3,000 pull requests a month by her and 11,000 by the team, 227 contributors in October, about 0.5% of pull requests reverted, a stable release every day and a faster app.

Four of her recommendations match principles LangSpan already had:

- Inevitable checks, where every agent debugging session becomes a check or an API or engineering change, never a rules line: EXE-012, [permanent defense](#every-failure-leaves-a-permanent-defense).
- Property-based UI testing: VER-005, [property-based testing](#verification-integrity), applied to the terminal interface and the dashboard with DES-016, [adversarial UI testing](#interaction-design).
- Verification as review, bound to the exact candidate: REV-005, [evidence-bound verification](engineering.md#reviewing-agent-changes), which ORG-008 extends.
- Formal and bounded checks of invariants: EXE-009, [invariant discovery](#ambitious-goals-and-empirical-verification), which ORG-012 extends with TLA+ and Lean.

The rest are these:

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Inverted pyramid | Invest in the [four layers](#every-failure-leaves-a-permanent-defense) widest first: the codebase, static checks, verification, then explanatory text. Every capability needs the first two. Spend on orchestration and on text only once the layers below them hold. | Convention: no tool assigns a defense to a layer. A change that adds a rule to a skill, a doc or `AGENTS.md` names the defense it considered in the codebase, a static check or verification, and why that layer can't hold the rule. A reviewer rejects it otherwise. |
| Codebase as the prompt | Agents copy the patterns they find, debt included. Remove a deprecated pattern instead of documenting it. For a bad pattern, first add a check that blocks new instances, then clean up the old ones while the count only falls. | The ratchets hold counts that only shrink: `scripts/ratchets.py`, run by `tests/ratchets.rs`, and `scripts/fixed-sleeps.py` in CI. A pattern removed to zero keeps its check. |
| Restricted APIs | Block a precision-sensitive API in product code. Allow it only inside one controlled abstraction that handles its hazards, such as a deadline, bounded output or the store's single write path. [The list below](#restricted-apis-in-langspan) gives LangSpan's. | `tests/ratchets.rs` runs the git and SQL bans and the per-file process and sleep ratchets in `scripts/ratchets.py`. |
| Structural boundaries | Give agents context through structure. The folder structure states who owns what, and dependency rules state which layer may use which. A boundary violation gets a dependency rule. | `crates/langspan-core/tests/architecture.rs` keeps the core free of effect adapters; the module-dependency ratchet in `scripts/ratchets.py` refuses a new cycle or outward edge. |
| Timers as a symptom | A sleep, timer or retry delay added to make something work hides an architectural conflict, usually an ordering two components don't share. Find the event both can observe and wait on it, or fix who owns the step. | `scripts/fixed-sleeps.py` refuses a new fixed sleep of 200 ms or more in tests. `tests/support/mod.rs` provides waits on a condition. The sleep ratchet in `scripts/ratchets.py` checks product code. |
| Code over comments | Block ordinary code comments ([ADR 0064](adr/0064-block-code-comments-in-favor-of-checks.md)). Put the information in a name, a type, a test or a check's diagnostic. Markdown and comments are an escape hatch: an agent justifies a workaround in one, and the next agent copies it. | The comment ratchet in `scripts/ratchets.py`, run by `tests/ratchets.rs`, caps comment lines per kind of file in `scripts/ratchets/comments.tsv`, and the caps only fall. Its failure names each new comment and how to say it in code. |
| Actionable diagnostics | A check's failure says what broke, where, and how to fix the root cause. The agent's next action is then the fix, not a suppression or a workaround. | Convention: no tool judges a message. A reviewer runs each new check against a violation and reads its output. The index ratchet's message in `scripts/ratchets.py`, "Use `.get(i)` and handle the missing element", is the model. |
| Review by evidence | Reduce review to verification artifacts: a recording or screenshots of the changed path, a state chart, a diagram, a model checker's result, and test counts. When the artifacts show the behavior, nothing is left to review by hand. | Convention: no check reads an artifact. A pull request that changes visible behavior attaches its artifacts. A reviewer judges from them and records anything they didn't show. |
| Runtime verification | Verify a change by running it with the tools a person uses to debug: the real terminal through tmux, the dashboard in a browser, logs, `langspan doctor` and a debugger. Check that the result matches the intent, not only that it runs. | `tests/tmux.rs` drives a real tmux server, and `scripts/dashboard-browser-check.mjs` loads the dashboard in a browser. Record the command and the observed result for the changed path. |
| Feature map | Keep a map of the product from the user's perspective: each feature, the commands and screens that reach it, and the name people and agents use for it. The map is the shared vocabulary for a request, a test and a review. | The map is [docs/feature-map.md](feature-map.md), generated by `scripts/gen-docs.py` from `docs/feature-map.json`; `tests/tool_count_in_docs.rs` fails when a top-level command, a Live section or a dashboard view has no feature in it. A reviewer checks that a change names a feature as the map names it. |
| Executable knowledge | When a verification skill repeats a procedure, turn it into a command-line tool that the skill runs. A tool is reusable and testable, and it costs fewer tokens than instructions. | `scripts/test-integrity.py`, `scripts/knowledge-check.py` and `scripts/ratchets.py` are the models; `tests/engineering_knowledge.rs` runs the knowledge check. |
| Formal models for key flows | Model a key flow across processes in TLA+, such as admission, leases and landing. Prove a key algorithm in Lean. Each model states its bounds and has a configuration that must fail. | Convention: no check runs a model in CI. The existing model is `docs/evidence/hot-path/model/HookReceipts.tla`; its README records the bounds, and its `Wait.cfg` found a progress failure that tests had missed. |
| User-facing state charts | Draw the states a user can see and the transitions between them. Review the chart beside recordings and screenshots of the same flow. A state with no way out, or a transition the chart lacks, is a finding. | Convention: no skill or check exists yet. Record the chart, the recording and each finding in the pull request. |
| Verification-weighted budget | Spend most of a crew's tokens on verification. She and an engineer she cites put about 70% of their daily tokens there. Plan about 70% of a crew's token budget for tests, runtime checks, review artifacts and models. | Convention: LangSpan doesn't yet measure tokens by purpose. Report the planned and the observed share for each crew run. |
| Foundation before automation | Automate a loop only after it produces accepted work by hand. Automating a poor loop produces more poor work and spends more tokens. Build the factory last. | Convention: a reviewer checks that a change automating a workflow cites the accepted-change rate and the repair rate of the loop it automates. |
| Post-release outer ring | After each release, an agent uses the released app as a user would and opens a pull request for each bug it finds. The pull request merges when the foundation's checks allow it. | Convention: not built yet. Record each post-release bug found by hand with the release and the pull request that fixed it. |

### Restricted APIs in LangSpan

The git and SQL checks in `scripts/ratchets.py` reject direct calls outside their named owners and reject baseline rows for either API. Process and sleep allow zero direct uses in an unlisted product file outside the abstraction. When a count falls, lower its row in `scripts/ratchets/restricted-apis.tsv`. Delete the row at zero. The `RESTRICTED_APIS` table names the exceptions and gives their reasons.

- **`unwrap`, `expect` and `panic!`.** No abstraction: product code returns an error that says what failed and what to do. The clippy lints in `scripts/check.sh` deny them outside tests.
- **Indexing and slicing, `v[i]` and `v[a..b]`.** Use `.get(i)` and `.get(a..b)` and handle the missing case. The index and slice ratchets in `scripts/ratchets.py` hold it, run by `tests/ratchets.rs`.
- **A fixed sleep of 200 ms or more in a test.** Use `wait_until` and `wait_for` in `tests/support/mod.rs`. `scripts/fixed-sleeps.py` holds it, and its allowlist only shrinks.
- **A test file's own `git` or hook helper.** Use `git` and `hook_call` in `tests/support/mod.rs`. The count ratchet in `tests/ratchets.rs` holds it.
- **Starting `git`.** Use `src/git.rs` for bounded output and a caller-owned deadline. The `git` ratchet checks direct git commands.
- **Starting any other process.** Use `src/process/bounded.rs` for short commands. Give an agent or service a lifecycle owner with cancellation. Give interactive terminal handoff its own operation without a timeout. The `process` ratchet checks other `Command::new` calls.
- **SQL.** Use `src/store.rs` and its modules for persisted state, with one write path through `commit_with_snapshot`. Use `src/graph.rs` and its modules for the source index. The `sql` ratchet permits `src/hook/hermes/state.rs` to read the Hermes host's database.
- **Sleeps and timers in product code.** Wait on an observed event or a caller-owned deadline. The `sleep` ratchet checks `thread::sleep` and `tokio::time::sleep`.

#### Remaining process and sleep calls

The [module-by-module migration order](engineering/restricted-api-migration.md) identifies the lifecycle or wait at each baseline site, its proposed owner and the behavior to preserve.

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
| Architectural leverage | Remove unnecessary work before making the rest faster. Replace twenty redundant calls with one suitable operation. | Profile the whole path before and after with `benchmarks/hot-path/bench.py` or the benchmark for that path. Compare end-to-end time, not one call. |
| Historical regression mining | Turn past failures from issues, commits, rollbacks, incidents and CI runs into a regression corpus. | Convention: no tool inventories past defects. Declare the range, count covered defects over all reproducible ones, and show each test failing on the defect and passing on the fix. |
| Invariant discovery | Write down each assumption. Prove what you can and look for counterexamples to the rest. A finite run is not a universal proof. | State the invariant, the argument or model, its bounds and any counterexample. Property suites: `crates/langspan-core/tests/properties.rs` and `tests/parser_properties.rs`. |
| Constructive research assumptions | Assume a large improvement or a proof exists to drive a hard search, then challenge it. Never report the assumption as a result. | Convention: only an independent check settles it. Record that check, or the failed search and where it stopped. |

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
| Differential testing | Replay identical inputs, clocks, seeds and schedules against baseline and candidate. Retain both outputs and explain each difference before acceptance. Compare the reference with itself first, to learn which fields vary between runs. A shadow path must not repeat an external effect. | Compare ordered decisions using `crates/langspan-core/tests/decision_golden.rs`. |
| Property-based testing | Generate inputs and interleavings for a stated invariant. Record the generator, seed, schedule bound, case count and minimized counterexample so someone else can replay it. | Replay minimized inputs with their original generator in `tests/parser_properties.rs` for parser changes. |
| Mutation testing | Inject a representative wrong decision or state transition. Confirm that the intended assertion fails for that defect. Record surviving and equivalent mutants separately. | Convention: a reviewer checks the mutant changes the intended behavior and reproduces the failing assertion. |
| Test integrity | Preserve assertions, cases, expected values, failure reporting and the set of checks that actually run. Reject changes that weaken or suppress a check to turn a failing result green. | Convention: a reviewer checks disputed assertion changes against the authorized contract and the old failing input. |
| Oracle independence | Identify shared parsers, transition code and assumptions. Two agreeing implementations can share a defect. Challenge agreement with a hand-derived vector or independently observed outcome. | Convention: a reviewer traces common dependencies and chooses an observation outside them. |
| Continuous regression detection | Compare successive candidate trees with retained correctness and performance baselines under the same conditions. Keep failures, timeouts and sample counts alongside timing distributions. | For storage correctness, rerun `tests/store_invariants.rs` alongside the retained workload. |
| Disposable implementations | Discard a candidate that misses correctness, performance or complexity criteria after the agreed budget. Keep its evidence and counterexamples for the next attempt. | Convention: the reviewer weighs complexity against the stated budget and inspects the recorded rejection. |
| Lossless failure summary | A shortened check or tool result keeps the exit status, the executed, failed and skipped counts, and the identity of each distinct failure, and says where the full record is. A summary that drops the one failing line looks green to the next agent. | `scripts/test-integrity.py` fails, with `counts`, on a result with no counts or no tests. Convention until a fixture test exercises each shortened result LangSpan produces: a reviewer checks the summary against the full log for a failure in the middle. |
| Protected acceptance criteria | Version behavioral contracts and their reference evidence. While LangSpan has one maintainer, the owner can authorize an intentional change to either. Record the affected revision and the intended difference. | Convention: the owner judges whether the new behavior is intended. Separate GitHub reviewer approval is a future step once another maintainer is available. |

For a large rewrite, aim to exercise millions of relevant inputs and schedules within the authorized budget. Report actual counts, bounds and coverage. Retain every distinct counterexample and its replay input. Track defects that escape to integration or release alongside the versions and workloads examined. Accept a candidate when it meets the frozen contract and demonstrates the intended improvement.

Fuzzing finds new inputs, differential testing compares outputs, and mutation testing measures whether tests detect defects. Use them together. Report mutations as killed, surviving, equivalent, timed out or inconclusive; an equivalent mutant is not a gap in the tests. For Rust, the candidate tools are `proptest` (already a dependency), cargo-fuzz (used by `fuzz/`), cargo-mutants and Loom. Run fault injection and mutations in a disposable copy, never in the shared checkout. Don't add a dependency only because this page names a technique; follow [dependencies and supply chain](engineering.md#dependencies-and-supply-chain).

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
| Vacuous truth | A universal check can pass when it evaluates nothing. Before reporting verification, establish the expected cases and count those that executed. An empty set of required checks lets a merge go through before CI starts, and a model in which success is unreachable satisfies every safety rule. | Select zero tests or omit a required shard. Verify the result is failed or explicitly inconclusive. For a model or property, show a trace that reaches the intended success. Check workflow changes against `tests/ci_workflows.rs` and inspect the actual test counts. |

These distinctions keep the principles above from being confused with each other:

- Safety is not liveness. A system that does nothing is safe and useless.
- Deadlock freedom is not starvation freedom. The system can progress while one participant waits forever.
- Eventual consistency is acceptable only where the contract allows it. A stale snapshot is not an authoritative read.
- Retry grace is not lease extension, and graceful degradation is not failing open.
- Optimistic presentation is not confirmation, and perceived latency is not measured latency.
- Progressive disclosure must not hide a consequential risk.
- Running a test is not the same as the test being effective.

Use the established name for a vague symptom, then its methods. Agents waiting indefinitely points to deadlock, starvation, liveness, resource ordering and bounded waits, not to more retries.

## Product experience standards

Apply these to changes in setup, the terminal interface, the CLI and demonstrations. Review the changed path in a real terminal.

- **TUI-first.** Start with the existing terminal flow. Before adding an interface, demonstrate the task the current flow cannot serve and record why extending it would fall short.
- **Keyboard-first.** Complete the task using the keyboard, including back, cancel and recovery. Check focus, a narrow terminal and the return to the shell.
- **Attention-first.** Put a blocked write or a failing gate ahead of routine activity. Seed both and ask a reviewer to find the item that needs action.
- **Causal storytelling.** For one actual refusal or recovery, show what happened, why it mattered, how it resolved and what the user can do next. Label any outcome still unknown.
- **Purposeful motion.** Name the state transition each animation communicates. Omit decorative motion. Try the next action while motion is playing and again with motion disabled. Input must respond immediately in both modes, and the state change must remain legible without animation.
- **Authentic demonstrations.** Record the actual product, build and command. Label replayed or simulated inputs where they appear. A reviewer compares the recording with the retained run before publication.

## Interaction design

Working code is not necessarily a good experience. These principles name why one interaction is better than another, so a reviewer can check it. They apply to the terminal interface, setup, the CLI and the website. Knowing a rule doesn't mean it was applied: review the rendered behavior.

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Codified taste | Turn a subjective judgment into a concrete decision and its reason, such as the response curve or how often the action happens. | Convention: taste needs a person. Write each finding as before, after and why, with a rendered example. |
| Frequency-based motion | The more often an action happens, the less it animates. Navigation, selection and the command palette are instant. | Convention: no tool counts use. List each animated action with how often it happens, then repeat the common path and compare. |
| Instant keyboard response | A key that opens or dismisses something takes effect on the next frame. Escape never waits for an exit animation. | Press Escape, then another key, during any effect; both act immediately. The terminal interface's input handling is tested in `src/cli/live/tests.rs`. |
| Perceptual responsiveness | When a transition is warranted, show the response early. Enter and exit on the one ease-out curve, `cubic-bezier(0.23, 1, 0.32, 1)`. Never use ease-in on an interface: its slow start seems to hang. | Convention: inspect the first frames of the transition in a recording. |
| Duration discipline | Keep motion short. A rare moment, such as finishing setup, may take longer, with a stated reason. | Convention: record each duration with its frequency and reason. |
| Spatial continuity | Motion goes from where something starts to where it ends. A panel opens from what opened it. | Convention: compare the origin, anchor and exit in a recording. |
| Object permanence | Something that already exists appears near its real size, not grown from nothing. | Convention: inspect the first rendered frame. |
| Immediate press feedback | Acknowledge input when it happens, not when the action finishes. | Convention: measure the time from input to the first visible change. |
| Motion accessibility | With motion reduced or off, every state change stays legible and every task completes. `LANGSPAN_NO_ANIMATION` keeps every effect still. | Run the task with `LANGSPAN_NO_ANIMATION` set. Setup's still frames are tested in `tests/setup/guide.rs`. |
| Targeted transitions | Animate the property that carries meaning, never everything that changes. On the website, name the properties instead of `transition: all`. | Convention: review the stylesheet or the effect; no lint covers it here. |
| Contextual exceptions | A default has a reason, and a deviation states its own. Don't apply every number blindly or ignore a default without one. | Convention: record the context and compare the rendered alternatives. |
| Design vocabulary | Turn a vague request into a named technique, such as pop-in, stagger, morph or rubber-banding. | Convention: a design names the effect, its purpose and the interaction it serves. |
| Comparative prototyping | When judgment matters, build materially different alternatives with the same content and compare them live. Four colors of one design are not alternatives. | Convention: record the alternatives and the decision. |
| Representative performance | Measure on representative hardware, a slow terminal and a phone, not only on the developer's machine. | Convention: no performance test covers rendering. Record frame time, input latency and CPU with the terminal and machine. |
| Mobile interaction integrity | On the website, use hover only where the device has it, size inputs so the browser doesn't zoom, and never disable zoom. | Convention: test on a touch device; the website's checks live in its own repository. |
| Adversarial UI testing | Feed the worst data: empty, one item, a 90-character name, 100 agents, a resize during refresh, a disconnected coordinator. | Exercise the matrix below in `src/cli/live/tests.rs` and in a real terminal. |
| Independent design review | Judge the rendered behavior, not the code or the presence of a design skill. | Convention: a reviewer who didn't build it performs the task, Escape included, and records what they saw. |
| Human creative judgment | Agents produce alternatives; a person decides where taste matters. | Convention: record the decision, its rationale and the alternatives. |
| Before, after and why | Write a design finding as the current behavior, the improvement and the reason. "Feels cheap" is not a finding. | Convention: a finding that lacks one of the three goes back to its author. |
| Accumulation of details | Consistent timing, origin, focus, wording and feedback add up. No detail is too small to matter. | Convention: review the whole journey in repeated use. |

Motion follows how often an action happens:

- Hundreds of times a day, such as keys and the command palette: no motion.
- Tens of times a day: short motion or none.
- Occasionally, such as dialogs and notices: a measured default.
- Rarely, such as finishing setup: room for a deliberate moment.

In the terminal, keyboard navigation and selection are instant. Feedback for a meaningful event is brief and never blocks input. Don't carry web scaling into the terminal; an effect that eases samples the same curve as the web. Input responsiveness and the user's motion setting take precedence over any effect.

On the website and the dashboard, these rules apply. The owner decided them on 4 December 2026, following Emil Kowalski's recommendations ([SRC-001](engineering/sources.md#registry)):

- One curve, `cubic-bezier(0.23, 1, 0.32, 1)`, for entering and exiting. Never ease-in.
- Interface motion stays under 300 ms; tooltips and menus take 150–250 ms. Modals, drawers and sheets may take up to 500 ms.
- An exit is shorter and simpler than its entrance, about 150–200 ms against 200–280 ms, and leaves the way it came.
- An explanatory replay, such as the hero and the dashboard's Live view, may take longer on the same curve, with a stated reason.
- A popover starts near scale 0.95 and grows from its trigger. A press can scale to about 0.97.

A faster spinner can make a wait feel shorter. Use that only on a wait that is real, and never in place of reducing it.

Test the terminal interface against this matrix:

- 0, 1, 10 and 100 agents, and many refusals at once.
- Long paths, Unicode graphemes, names and messages, and singular wording ("1 note", not "1 notes").
- Narrow terminals, resizing and monochrome.
- Fast keyboard input during a refresh.
- A stale, disconnected or reconnected coordinator, and missing GitHub or Value data.
- Paused and resumed data, a slow renderer and motion off.
- Interrupted setup, and the shell restored after an error.

## Multi-agent execution

More agents help only while there is ready, independent, checkable work. These principles apply to dispatch, crews and any change that runs several agents on one goal. Use LangSpan's own coordination records and landing gate rather than a second task owner.

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Useful parallelism | Size the crew to the ready, independent, checkable tasks, not to the backlog or the agents available. Two hundred failing tests from one cause are one task. | Convention: no tool counts ready work. Record the ready tasks, accepted throughput, idle time and duplicate work for the run. |
| Critical path | Clear a shared blocker before fanning out, then repartition what is left. | Convention: record the dependency graph and how long the blocker held the rest. |
| Role separation | One lead plans, assigns and tracks. Workers take bounded pieces with acceptance criteria. Keep the lead's hands off the work: a prompt that says to delegate leaves the choice to the model, so give the lead only dispatch and message tools. The lead sends each task to a worker in the background and doesn't wait for it, so it stays free to answer. | Convention: record who leads and each worker's scope. In Claude Code, `.claude/agents/lead.md` limits the lead to `Agent(worker)` and `SendMessage`; a person checks the tools list when it changes. |
| Externalized shared state | Keep who owns what, what is blocked and what is done in the coordinator, not in an agent's context. Give each request, thread, worker and report an ID that links to the next, so a lead recalls an old task by following IDs instead of loading every log. | Restart a worker and check that it rejoins from the coordinator's records. Dispatch counts working agents from those records, tested in `tests/dispatch.rs`. |
| Contention-aware coordination | Keep claims and updates short, atomic and recoverable. Avoid long-held global locks; LangSpan's admissions and leases expire. Accept a result only from the current claim: a worker whose claim lapsed can't complete the task after another took it. | `tests/landing.rs` exercises the push turn, expiry and recovery. |
| Isolation and integration | Separate independent work where it helps, and always verify the combined tree. Isolation doesn't remove semantic conflicts. | The landing gate checks the exact combined tree; `tests/landing.rs` covers it. |
| Partitioned diagnosis | Use a trusted reference to narrow a failure to one subset, then verify the whole system. | Convention: record the reference, the subsets and the final full check. |
| Adaptive decomposition | Split a blocking task only into subtasks that each have their own check. | Convention: record each subtask's check and the integrated result. |
| Checker-driven completion | Done means an independent check passed against a protected specification. Local success is not integrated success, and an agent's own report is not a check. A worker reports a short conclusion with the check it ran and where its evidence is; the detail goes on the pull request. A lead's summary of those reports is not acceptance either. | Convention: report the check, the specification's identity and the exact tree. |
| Model capability | Choose a model, host and effort that can do the task. More workers don't fix a model that can't solve a piece. The same model scores differently in different harnesses, and more effort can cost more and pass fewer checks. | Convention: pilot representative tasks before scaling, and record accepted work per model, host and effort. |
| Marginal economics | Add a worker only while the time it saves is worth its cost and risk. | Convention: compare one, three and five workers on the same work, and report the cost per accepted task. |
| Bounded delegation | Limit spawning depth, fan-out, budget and time. A stalled run stops and reports. A session that loops without progress is stalled even while it runs, so judge progress against the task, not activity. | Dispatch's `--max` limit is tested in `tests/dispatch.rs`. Record the budget and the final report for other runs. |
| Human judgment bottlenecks | Keep tightly coupled, subjective decisions with one owner. Parallel alternatives help only when someone chooses between them. A person's attention is the scarcer resource: ask a person only for a decision or a sign-off, and let a notice speak only when someone must act. | Convention: record the owner and the decision. |
| Deterministic routing | Let code admit, drop and route events on fixed conditions, such as the source, an allowlist or the task that owns a thread, before any model reads them. A model judges only what those rules can't decide, and a follow-up goes straight to the worker that owns its task. | Convention: list each event source and the rule that drops it, routes it or passes it to a model. LangSpan's admission is decided in code by `decide` in `langspan-core`, with no model call. |
| Cache-stable context | Keep what a session has already sent unchanged, so the provider's prompt cache keeps reading it. Start the right model for each worker instead of switching a session's; don't compact or restart a lead without a reason; keep the tool list stable once a session runs. What LangSpan injects is appended after everything else, and the MCP tool list and server instructions stay byte-identical within a session, with dates, session IDs and counts kept out of stable text. | Convention: check `/usage` or `codex exec --json` `cached_input_tokens` for a run, and report cache-read, cache-write and uncached input tokens separately. [The reference](../.agents/skills/performance-engineering/references/prompt-cache.md) lists the rules. Whether LangSpan's injections lower a hit rate is unmeasured. |
| Machine budget | Share one checkout and one build cache. If a task needs a separate worktree or build folder, its creator removes it once the work has landed and the tree is clean. Allow at most about one concurrent heavy build per three cores. Stop adding agents when load exceeds the core count or the coordinator slows. | Convention: the lead checks machine load and coordinator response before adding a worker. Enforcement of the shared cache, build budget and cleanup is pending in [#1249](https://github.com/Langspan/LangSpan.dev/issues/1249), the [permanent defense](#every-failure-leaves-a-permanent-defense) for this failure. |

Starting with three to five agents is a heuristic, not a law. The useful width depends on ready work, model capability, the serial critical path, coordination overhead, how fast checks run and cost. Measure accepted, integrated work per hour and per unit of cost, and count waiting, contention, duplicate fixes and rework. A task's check is not necessarily the whole product's check.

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
