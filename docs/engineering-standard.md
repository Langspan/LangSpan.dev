# Engineering standard

The principles LangSpan's code and reviews follow. Each row names the check
that holds it, or starts with "Convention:" and says why a person must judge
it. `tests/readme_and_agent_docs.rs` fails a row that does neither, and
[the catalog](engineering/catalog.md) gives each principle an ID and a skill.

## The review groups

1. **Product experience**: the [named principles](#engineering-and-product-principles).
2. **Systems correctness**: state the forbidden outcome, the condition for progress and the authoritative transition; keep counterexamples and bounds.
3. **Engineering assurance**: the [review practices](engineering.md#reviewing-agent-changes).
4. **Ambitious execution**: the [practices below](#ambitious-goals-and-empirical-verification).
5. **Interface design**: the [terminal standards](#product-experience-standards) and [interaction design](#interaction-design), checked in a real terminal.
6. **Product communication**: [Stop → Stay → Feel → Finish → Send](#product-communication).
7. **Verification integrity**: [the principles](#verification-integrity) that keep an implementer from redefining what passes.
8. **Multi-agent execution**: [sizing and coordinating](#multi-agent-execution) shared work.
9. **Organic engineering**: [checks before rules](#organic-engineering).

## Every failure leaves a permanent defense

The owner's core principle (4 December 2026, [SRC-017](engineering/sources.md#registry)): every failure leaves the system more able to prevent its class. Put the defense in the lowest layer that holds it: the codebase (types, APIs, structure), then static checks, then verification, and text only for what needs human judgment. A rules line is not a defense when a check is feasible. Stop a process known to be producing the wrong outcome at once, then add the defense.

| Principle | Mandatory agent behavior | Acceptance criterion |
| --- | --- | --- |
| Permanent defense | Name the failure's class and defend it in the lowest layer that can hold it. | Convention: no tool judges whether a defense covers a class. Record the class, the layer and an issue for anything weaker ([example](../.agents/skills/regression-elimination/references/permanent-defenses.md)). |
| Codify verified lessons | Capture what worked or failed in the strongest form the evidence supports. | Convention: a reviewer judges whether the next person can use the lesson. |

## Organic engineering

The owner adopted Lauren Tan's recommendations ([SRC-017](engineering/sources.md#registry)) on 4 December 2026.

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Inverted pyramid | Invest in the codebase and static checks before text or orchestration. | Convention: a change that adds a rule to a doc or skill names the stronger layer it considered and why it can't hold the rule. |
| Codebase as the prompt | Agents copy what they find. Block new instances of a bad pattern, then shrink the old ones. | `scripts/ratchets.py`, run by `tests/ratchets.rs`, and `scripts/fixed-sleeps.py`. |
| Restricted APIs | Allow a hazardous API only inside the one abstraction that handles it. | `tests/ratchets.rs` runs the bans in `scripts/ratchets.py` ([list](#restricted-apis-in-langspan)). |
| Structural boundaries | Folder structure states ownership; dependency rules state layering. | `crates/langspan-core/tests/architecture.rs` and the module-dependency ratchet in `scripts/ratchets.py`. |
| Timers as a symptom | A sleep added to make something work hides an ordering conflict; wait on an observable event. | `scripts/fixed-sleeps.py` and the sleep ratchet in `scripts/ratchets.py`. |
| Code over comments | Put the information in a name, type, test or diagnostic ([ADR 0064](adr/0064-block-code-comments-in-favor-of-checks.md)). | The comment ratchet in `scripts/ratchets.py`, run by `tests/ratchets.rs`. |
| Actionable diagnostics | A check's failure says what broke, where, and how to fix the cause. | Convention: no tool judges a message; a reviewer runs each new check on a violation and reads it. |
| Review by evidence | Review recordings, charts, model results and test counts, not prose. | Convention: no check reads an artifact. |
| Runtime verification | Run the change with the tools a person debugs with. | `tests/tmux.rs` and `scripts/dashboard-browser-check.mjs`. |
| Feature map | One user-facing name per feature, shared by requests, tests and reviews. | `tests/tool_count_in_docs.rs` checks [the map](feature-map.md) against the commands and views. |
| Executable knowledge | Turn a repeated verification procedure into a tested tool. | `scripts/knowledge-check.py`, run by `tests/engineering_knowledge.rs`. |
| Formal models for key flows | Model admission, leases and landing in TLA+; each model has a configuration that must fail. | Convention: no model runs in CI; see `docs/evidence/hot-path/model/HookReceipts.tla`. |
| User-facing state charts | Chart the states a user sees; a state with no way out is a finding. | Convention: no check exists. |
| Verification-weighted budget | Plan about 70% of a crew's tokens for verification. | Convention: tokens aren't measured by purpose. |
| Foundation before automation | Automate a loop only after it produces accepted work by hand. | Convention: a reviewer checks the automated loop's acceptance and repair rates. |
| Post-release outer ring | After a release, use it as a user would and fix what breaks. | Convention: not built. |

### Restricted APIs in LangSpan

`RESTRICTED_APIS` in `scripts/ratchets.py` lists each restricted API, its owner and its exceptions, and its failure names the replacement. The clippy panic lints in `scripts/check.sh` deny `unwrap`, `expect` and `panic!` outside tests. The [migration order](engineering/restricted-api-migration.md) covers the remaining process and sleep calls.

## Ambitious goals and empirical verification

Pursue one measurable objective through the simplest correct change, starting from the [stretch targets](engineering.md#stretch-targets).

| Principle | Mandatory agent behavior | Acceptance criterion |
| --- | --- | --- |
| Ambitious objectives | Challenge an assumed limit. | Convention: a reviewer judges whether the outcome matters; record the baseline and target. |
| Hill climbing | Baseline, experiment, measure, keep improvements, repeat. | `benchmarks/hot-path/bench.py` for hook latency; keep unsuccessful runs. |
| Empirical verification | Fix success before work begins, as an executable check on named inputs. | Convention: a reviewer judges whether the measure fits the objective. |
| Adversarial verification | Have an independent agent try to disprove the result. | Convention: independence needs review. |
| Research persistence | Keep a failed hypothesis and try a different method within budget. | Convention: a reviewer judges whether the alternative is different. |
| First-principles investigation | Start from source, raw measurements and reproducible failures. | Convention: provenance needs review. |
| Constraint preservation | Define correctness and security before optimizing. | `tests/protocol.rs` for wire contracts; reject gains that weaken a check. |
| Architectural leverage | Remove work before speeding up the rest. | Compare end to end with `benchmarks/hot-path/bench.py`. |
| Historical regression mining | Turn past failures into a regression corpus. | Convention: no tool inventories past defects. |
| Invariant discovery | Write down each assumption; prove it or find a counterexample. | `crates/langspan-core/tests/properties.rs` and `tests/parser_properties.rs`. |
| Constructive research assumptions | Assume a large gain exists to drive a search; never report the assumption. | Convention: only an independent check settles it. |

### Lauren’s four engineering prompts

Use each only for a scoped, authorized objective with a named contract and baseline:

- **Make this 100× faster.** Profile the whole path; keep p50, p95, p99 and timeouts before and after.
- **Delete half the codebase without breaking anything.** Show equivalence with contract, host and security-boundary checks.
- **Turn every bug we’ve ever fixed into a property test.** Show each test failing on the defect.
- **Find all implicit invariants. Formally prove them or find counterexamples.** State the proven domain, bounds and open cases.

### Product communication

Tuan Le’s **Stop → Stay → Feel → Finish → Send** gives a product story five jobs: a recognizable situation, a reason to continue, a concrete consequence, the real ending, and a verifiable takeaway. Label simulated inputs.

## Verification integrity

The implementing agent can't decide alone what counts as correct. Record the baseline revision and acceptance criteria before a rewrite.

| Principle | What to do and what the reviewer checks | Evidence to inspect |
| --- | --- | --- |
| Independent test oracle | Derive expectations from a source independent of the candidate. | Convention: a reviewer traces the expectation's source. |
| Characterization testing | Capture behavior before refactoring; list known defects separately. | `crates/langspan-core/tests/replay.rs`. |
| Differential testing | Replay identical inputs against baseline and candidate; explain each difference. | `crates/langspan-core/tests/decision_golden.rs`. |
| Property-based testing | Generate inputs for a stated invariant; keep the seed and minimized case. | `tests/parser_properties.rs`. |
| Mutation testing | Inject a wrong decision and confirm the intended assertion fails. | Convention: a reviewer checks the mutant is meaningful. |
| Test integrity | Never weaken or suppress a check to turn it green. | Convention: a reviewer checks disputed assertion changes. |
| Oracle independence | Two agreeing implementations can share a defect. | Convention: a reviewer finds an observation outside shared code. |
| Continuous regression detection | Compare successive candidates with retained baselines. | `tests/store_invariants.rs` for storage. |
| Disposable implementations | Discard a candidate that misses its criteria after the budget. | Convention: a reviewer weighs complexity against the budget. |
| Lossless failure summary | A shortened result keeps the exit status, counts and each failure's identity. | `scripts/test-integrity.py` fails a result with no counts. |
| Protected acceptance criteria | Only the owner authorizes a change to a contract or its reference evidence. | Convention: the owner judges intent. |

## Standards are enforced in CI

A rule that matters has a check. A rule without one is marked **Convention** with the reason.

## Principles

| Principle | In this codebase | Check |
| --- | --- | --- |
| DRY | Each rule, formula and wire format has one owner. | Convention: no tool tells a second copy from look-alike code; `tests/cli_transcript.rs` catches drifting outputs. |
| SOLID, adapted to Rust | A port is a trait or function argument; an adapter implements it. | `crates/langspan-core/tests/architecture.rs`. |
| Separation of concerns | The pure core decides; adapters do I/O. | `crates/langspan-core/tests/architecture.rs` and `scripts/ratchets.py`. |
| High cohesion, low coupling | Split by concern, not by line count. | `scripts/ratchets.py`. |
| Information hiding | Private or `pub(crate)` unless another crate needs it. | `scripts/ratchets.py` and the `unreachable_pub` lint in `src/lib.rs`. |
| Design by contract | Parse input into typed, size-bounded structures at the edge. | `tests/parser_properties.rs` and `tests/protocol.rs`. |
| Fail fast | Input-driven code returns an actionable error; unparseable stored data stops the load. | `scripts/check.sh` panic lints and `tests/store.rs`. |
| Least privilege | Local sockets, owner-only files, no credentials. | `tests/daemon.rs` and `scripts/test-foreign-home.sh`. |
| Defense in depth | A safety control denies when it fails. | `deny.toml`, `scripts/advisory-ignores.py` and `scripts/content-check.py`. |
| KISS | The least code that solves the problem. | Convention: no tool judges simplicity. |
| YAGNI | No abstraction before its second use. | Convention: no tool sees an unused option; `scripts/check.sh` runs `cargo machete`. |

## Engineering and product principles

Use these names in designs and reviews. A linked suite is where to exercise the criterion.

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Coyote time | Tolerate timing error and retries; replay with the original identity; expiry stays authoritative. | Drop an acknowledgment, retry, assert one effect; see `tests/spool.rs`. |
| Hitstop | Give a consequential action a brief, distinct response without blocking input. | Convention: a reviewer judges whether the feedback is noticeable. |
| Impact frame | A change that needs attention breaks the routine pattern; routine refreshes stay quiet. | Convention: a reviewer judges the interruption's importance. |
| Perceived latency | Cut elapsed time first, then show real progress. | `benchmarks/hot-path/bench.py`. |
| Optimistic UI | Separate requested, pending and confirmed; "landed" means a confirmed ref update. | `tests/landing.rs`. |
| Graceful degradation | Isolate a failure and name what is lost; protected writes keep their policy. | `tests/spool.rs`. |
| Progressive disclosure | Show what the current decision needs, without hiding a consequential risk. | `tests/setup/guide.rs`. |
| Information scent | Name actions after the user's goal. | Convention: an unfamiliar reviewer finds a blocked edit's cause unaided. |
| Liveness | Useful work eventually progresses under stated assumptions. | `tests/landing.rs`. |
| Deadlock freedom | Define who holds what, acquisition order and recovery. | `tests/landing.rs`. |
| Linearizability | Define the instant an operation takes effect. | `tests/messages/output.rs`. |
| Vacuous truth | A check that evaluates nothing passes; count what ran. | `tests/ci_workflows.rs`. |

Safety is not liveness, retry grace is not lease extension, graceful degradation is not failing open, and running a test is not the test being effective.

## Product experience standards

Review the changed path in a real terminal.

- **TUI-first.** Extend the existing terminal flow before adding an interface.
- **Keyboard-first.** Finish the task, back, cancel and recovery by keyboard.
- **Attention-first.** A blocked write or failing gate comes before routine activity.
- **Causal storytelling.** Show what happened, why, how it resolved and what to do next.
- **Purposeful motion.** Each animation names its transition; input stays immediate with motion on or off.
- **Authentic demonstrations.** Record the real product; label replayed input.

## Interaction design

Review the rendered behavior, not the code.

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Codified taste | Turn a judgment into a decision and its reason. | Convention: taste needs a person. |
| Frequency-based motion | The more often an action happens, the less it animates. | Convention: no tool counts use. |
| Instant keyboard response | Escape and other keys act on the next frame, during any effect. | `src/cli/live/tests.rs`. |
| Perceptual responsiveness | Enter and exit on `cubic-bezier(0.23, 1, 0.32, 1)`; never ease-in. | Convention: inspect a recording's first frames. |
| Duration discipline | Keep motion short; a rare moment may take longer with a reason. | Convention: record each duration's reason. |
| Spatial continuity | Motion goes from origin to destination. | Convention: compare in a recording. |
| Object permanence | Existing things appear near their real size. | Convention: inspect the first frame. |
| Immediate press feedback | Acknowledge input when it happens. | Convention: measure input to first change. |
| Motion accessibility | `LANGSPAN_NO_ANIMATION` keeps every effect still and every task completes. | `tests/setup/guide.rs`. |
| Targeted transitions | Animate only the property that carries meaning. | Convention: no lint covers it. |
| Contextual exceptions | A deviation from a default states its reason. | Convention: compare rendered alternatives. |
| Design vocabulary | Name the technique: pop-in, stagger, morph. | Convention: a design names the effect. |
| Comparative prototyping | Compare materially different alternatives live. | Convention: record the decision. |
| Representative performance | Measure on slow terminals and phones too. | Convention: no rendering performance test. |
| Mobile interaction integrity | Hover only where it exists; never disable zoom. | Convention: the website's own repository checks it. |
| Adversarial UI testing | Feed empty, huge, Unicode, 100-agent, resize and disconnected cases. | `src/cli/live/tests.rs`. |
| Independent design review | Someone who didn't build it performs the task. | Convention: record what they saw. |
| Human creative judgment | Agents produce alternatives; a person decides taste. | Convention: record the decision. |
| Before, after and why | A design finding states all three. | Convention: a finding lacking one goes back. |
| Accumulation of details | Consistent timing, focus and wording add up. | Convention: review the whole journey. |

On the website and dashboard (owner, 4 December 2026, [SRC-001](engineering/sources.md#registry)): interface motion under 300 ms, modals up to 500 ms, exits shorter than entrances, popovers from scale 0.95 at their trigger.

## Multi-agent execution

More agents help only while there is ready, independent, checkable work. Use LangSpan's own records and landing gate, not a second task owner.

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Useful parallelism | Size the crew to ready, independent tasks. | Convention: no tool counts ready work. |
| Critical path | Clear a shared blocker before fanning out. | Convention: record the blocker. |
| Role separation | One lead dispatches; workers take bounded pieces. | Convention: a person checks `.claude/agents/lead.md`'s tools when they change. |
| Externalized shared state | Ownership and progress live in the coordinator, linked by IDs. | `tests/dispatch.rs`. |
| Contention-aware coordination | Short, expiring claims; accept results only from the current claim. | `tests/landing.rs`. |
| Isolation and integration | Always verify the combined tree. | `tests/landing.rs`. |
| Partitioned diagnosis | Narrow a failure against a trusted reference, then check the whole. | Convention: record the reference. |
| Adaptive decomposition | Split only into subtasks with their own checks. | Convention: record each check. |
| Checker-driven completion | Done means an independent check passed on the exact tree. | Convention: report the check and tree. |
| Model capability | More workers don't fix a model that can't do the piece. | Convention: pilot before scaling. |
| Marginal economics | Add a worker only while it pays for itself. | Convention: report cost per accepted task. |
| Bounded delegation | Limit depth, fan-out, budget and time; a looping session is stalled. | `tests/dispatch.rs`. |
| Human judgment bottlenecks | Ask a person only for a decision or sign-off. | Convention: record the owner. |
| Deterministic routing | Code routes events on fixed conditions before any model reads them. | Convention: list each source and its rule. |
| Cache-stable context | Keep sent context and the tool list unchanged within a session ([rules](../.agents/skills/performance-engineering/references/prompt-cache.md)). | Convention: report cache reads and writes per run. |
| Machine budget | One checkout and build cache; about one heavy build per three cores. | Convention: enforcement pending in [#1249](https://github.com/Langspan/LangSpan.dev/issues/1249). |

## What must not be split

A change that splits one of these needs an ADR: `decide` and `apply` in `langspan-core`, the single `Event` and `State` types, `commit_with_snapshot` in `src/store.rs`, and the frozen protocol shape functions in `src/protocol.rs`. Convention: a second entry point can appear under any name, so reviewers hold it.
