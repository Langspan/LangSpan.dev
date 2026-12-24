# Engineering standard

The principles LangSpan's code and reviews follow. Each row names the check
that holds it, or starts with "Convention:" and says why a person must judge
it. `gate-checks knowledge-check` fails a row that does neither, and
[the catalog](engineering/catalog.md) gives each principle an ID and a skill.

## The review groups

1. **Product experience**: the [named principles](#engineering-and-product-principles).
2. **Engineering assurance**: the [review practices](engineering.md#reviewing-agent-changes).
3. **Ambitious execution**: the [practices below](#ambitious-goals-and-empirical-verification).
4. **Interface design**: the [terminal standards](#product-experience-standards) and [interaction design](#interaction-design), checked in a real terminal.
5. **Multi-agent execution**: [sizing and coordinating](#multi-agent-execution) shared work.
6. **Organic engineering**: [checks before rules](#organic-engineering).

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
| Codebase as the prompt | Agents copy what they find. Block new instances of a bad pattern, then shrink the old ones. | `tools/gate-checks`, run by `tests/ratchets.rs`, and `tools/gate-checks/src/rules/test_waits.rs`. |
| Restricted APIs | Allow a hazardous API only inside the one abstraction that handles it. | `tests/ratchets.rs` runs the bans in `tools/gate-checks/src/rules/restricted.rs`. |
| Structural boundaries | Folder structure states ownership; dependency rules state layering. | `crates/langspan-core/tests/core/architecture.rs` and the module-dependency ratchet in `tools/gate-checks`. |
| Timers as a symptom | A sleep added to make something work hides an ordering conflict; wait on an observable event. | `tools/gate-checks/src/rules/test_waits.rs` and the sleep ratchet, `tools/gate-checks/src/rules/restricted.rs`. |
| Code over comments | Put the information in a name, type, test or diagnostic ([ADR 0064](adr/0064-block-code-comments-in-favor-of-checks.md)). | The comment ratchet, `tools/gate-checks/src/rules/comments.rs`, run by `tests/ratchets.rs`. |
| Actionable diagnostics | A check's failure says what broke, where, and how to fix the cause. | Convention: no tool judges a message; a reviewer runs each new check on a violation and reads it. |
| Review by evidence | Review recordings, charts, model results and test counts, not prose. | Convention: no check reads an artifact. |
| Runtime verification | Run the change with the tools a person debugs with. | `tests/swarm/tmux.rs` and `scripts/dashboard-browser-check.mjs`. |
| Feature map | One user-facing name per feature, shared by requests, tests and reviews. | `tests/tool_count_in_docs.rs` checks [the map](feature-map.md) against the commands and views. |
| Executable knowledge | Turn a repeated verification procedure into a tested tool. | `tools/gate-checks/src/cmd/knowledge_check.rs`, run by `tests/engineering_knowledge.rs`. |
| Formal models for key flows | Model admission, leases and landing in TLA+; each model has a configuration that must fail. | Convention: no model runs in CI; see `docs/evidence/hot-path/model/HookReceipts.tla`. |
| User-facing state charts | Chart the states a user sees; a state with no way out is a finding. | Convention: no check exists. |
| Verification-weighted budget | Plan about 70% of a crew's tokens for verification. | Convention: tokens aren't measured by purpose. |
| Foundation before automation | Automate a loop only after it produces accepted work by hand. | Convention: a reviewer checks the automated loop's acceptance and repair rates. |
| Post-release outer ring | After a release, use it as a user would and fix what breaks. | Convention: not built. |

## Ambitious goals and empirical verification

Pursue one measurable objective through the simplest correct change, starting from the [stretch targets](engineering.md#stretch-targets).

| Principle | Mandatory agent behavior | Acceptance criterion |
| --- | --- | --- |
| Ambitious objectives | Challenge an assumed limit. | Convention: a reviewer judges whether the outcome matters; record the baseline and target. |
| Hill climbing | Baseline, experiment, measure, keep improvements, repeat. | `tests/coordinator/hot_path_bench/bench.rs` for hook latency; keep unsuccessful runs. |
| Empirical verification | Fix success before work begins, as an executable check on named inputs. | Convention: a reviewer judges whether the measure fits the objective. |
| Adversarial verification | Have an independent agent try to disprove the result. | Convention: independence needs review. |
| Research persistence | Keep a failed hypothesis and try a different method within budget. | Convention: a reviewer judges whether the alternative is different. |
| First-principles investigation | Start from source, raw measurements and reproducible failures. | Convention: provenance needs review. |
| Constraint preservation | Define correctness and security before optimizing. | `tests/quick/protocol.rs` for wire contracts; reject gains that weaken a check. |
| Architectural leverage | Remove work before speeding up the rest. | Compare end to end with `tests/coordinator/hot_path_bench/bench.rs`. |
| Historical regression mining | Turn past failures into a regression corpus. | Convention: no tool inventories past defects. |
| Invariant discovery | Write down each assumption; prove it or find a counterexample. | `crates/langspan-core/tests/core/properties.rs` and `tests/quick/parser_properties.rs`. |
| Constructive research assumptions | Assume a large gain exists to drive a search; never report the assumption. | Convention: only an independent check settles it. |

### Lauren’s four engineering prompts

Use each only for a scoped, authorized objective with a named contract and baseline.

### Product communication

Tuan Le’s **Stop → Stay → Feel → Finish → Send** gives a product story five jobs: a recognizable situation, a reason to continue, a concrete consequence, the real ending, and a verifiable takeaway. Label simulated inputs.

## Verification integrity

| Principle | What to do and what the reviewer checks | Evidence to inspect |
| --- | --- | --- |
| Independent test oracle | Derive expectations from a source independent of the candidate. | Convention: a reviewer traces the expectation's source. |
| Characterization testing | Capture behavior before refactoring; list known defects separately. | `crates/langspan-core/tests/core/replay.rs`. |
| Differential testing | Replay identical inputs against baseline and candidate; explain each difference. | `crates/langspan-core/tests/decision_golden.rs`. |
| Property-based testing | Generate inputs for a stated invariant; keep the seed and minimized case. | `tests/quick/parser_properties.rs`. |
| Mutation testing | Inject a wrong decision and confirm the intended assertion fails. | Convention: a reviewer checks the mutant is meaningful. |
| Test integrity | Never weaken or suppress a check to turn it green. | `gate-checks test-integrity` and `.github/workflows/test-integrity.yml` escalate flagged changes to human review and record the findings. The `Test integrity` check fails until an `OWNER`, `MEMBER` or `COLLABORATOR` account (not the author) approves the current head commit. A reviewer GitHub App listed in `REVIEWER_APPS` (`tools/gate-checks/src/hosted/test_integrity/reviewers.rs`, bot login and numeric user id) can also clear it, but only when every finding is a modified (not deleted) golden file (`changed_golden_file`), the findings are for the approved head (or its merge ref) and the diff touches no hosted policy path; deleted, loosened, skipped or gated tests, CI or selection changes and changes to the checker, its allowlist or other hosted policy still need a human. The allowlist holds one app, `langspan-reviewer[bot]` (user id 368378232). The check is not required on the `main` ruleset until after the burst proof. The workflow adds the `tier-2` label when it exists in the repository and never removes it automatically. |
| Oracle independence | Two agreeing implementations can share a defect. | Convention: a reviewer finds an observation outside shared code. |
| Continuous regression detection | Compare successive candidates with retained baselines. | `tests/quick/store_invariants.rs` for storage. |
| Disposable implementations | Discard a candidate that misses its criteria after the budget. | Convention: a reviewer weighs complexity against the budget. |
| Lossless failure summary | A shortened result keeps the exit status, counts and each failure's identity. | `gate-checks test-integrity counts` (`tools/gate-checks/src/hosted/test_integrity.rs`) fails a result with no counts. |
| Protected acceptance criteria | Only the owner authorizes a change to a contract or its reference evidence. | Convention: the owner judges intent. |

## Principles

| Principle | In this codebase | Check |
| --- | --- | --- |
| DRY | Each rule, formula and wire format has one owner. | Convention: no tool tells a second copy from look-alike code; `tests/shipped/cli_transcript.rs` catches drifting outputs. |
| SOLID, adapted to Rust | A port is a trait or function argument; an adapter implements it. | `crates/langspan-core/tests/core/architecture.rs`. |
| Separation of concerns | The pure core decides; adapters do I/O. | `crates/langspan-core/tests/core/architecture.rs` and `tools/gate-checks`. |
| High cohesion, low coupling | Split by concern, not by line count. | `tools/gate-checks`. |
| Information hiding | Private or `pub(crate)` unless another crate needs it. | `tools/gate-checks` and the `unreachable_pub` lint in `src/lib.rs`. |
| Design by contract | Parse input into typed, size-bounded structures at the edge. | `tests/quick/parser_properties.rs` and `tests/quick/protocol.rs`. |
| Fail fast | Input-driven code returns an actionable error; unparseable stored data stops the load. | `scripts/check.sh` panic lints and `tests/quick/store.rs`. |
| Defense in depth | A safety control denies when it fails. | `deny.toml`, `tools/gate-checks/src/cmd/advisory_ignores.rs` and `tools/gate-checks`. |
| KISS | The least code that solves the problem. | Convention: no tool judges simplicity. |
| YAGNI | No abstraction before its second use. | Convention: no tool sees an unused option; `scripts/check.sh` runs `cargo machete`. |

## Engineering and product principles

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Coyote time | Tolerate timing error and retries; replay with the original identity; expiry stays authoritative. | Drop an acknowledgment, retry, assert one effect; see `tests/hosts/spool.rs`. |
| Hitstop | Give a consequential action a brief, distinct response without blocking input. | Convention: a reviewer judges whether the feedback is noticeable. |
| Impact frame | A change that needs attention breaks the routine pattern; routine refreshes stay quiet. | Convention: a reviewer judges the interruption's importance. |
| Perceived latency | Cut elapsed time first, then show real progress. | `tests/coordinator/hot_path_bench/bench.rs`. |
| Optimistic UI | Separate requested, pending and confirmed; "landed" means a confirmed ref update. | `tests/land/landing.rs`. |
| Graceful degradation | Isolate a failure and name what is lost; protected writes keep their policy. | `tests/hosts/spool.rs`. |
| Progressive disclosure | Show what the current decision needs, without hiding a consequential risk. | `tests/setup/guide.rs`. |
| Information scent | Name actions after the user's goal. | Convention: an unfamiliar reviewer finds a blocked edit's cause unaided. |
| Liveness | Useful work eventually progresses under stated assumptions. | `tests/land/landing.rs`. |
| Deadlock freedom | Define who holds what, acquisition order and recovery. | `tests/land/landing.rs`. |
| Linearizability | Define the instant an operation takes effect. | `tests/coordinator/messages/output.rs`. |
| Vacuous truth | A check that evaluates nothing passes; count what ran. | `tests/ci_workflows.rs`. |

Safety is not liveness, retry grace is not lease extension, graceful degradation is not failing open, and running a test is not the test being effective.

## Product experience standards

- **Host-first.** Extend the CLI and the hosts' own status lines before adding an interface.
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
| Instant keyboard response | Escape and other keys act on the next frame, during any effect. | Convention: LangSpan has no screen of its own; prompts read one answer. |
| Perceptual responsiveness | Enter and exit on `cubic-bezier(0.23, 1, 0.32, 1)`; never ease-in. | Convention: inspect a recording's first frames. |
| Duration discipline | Keep motion short; a rare moment may take longer with a reason. | Convention: record each duration's reason. |
| Spatial continuity | Motion goes from origin to destination. | Convention: compare in a recording. |
| Object permanence | Existing things appear near their real size. | Convention: inspect the first frame. |
| Immediate press feedback | Acknowledge input when it happens. | Convention: measure input to first change. |
| Motion accessibility | Every task completes with motion off. The CLI has no motion. | `tests/coordinator/redteam_cli.rs`. |
| Targeted transitions | Animate only the property that carries meaning. | Convention: no lint covers it. |
| Contextual exceptions | A deviation from a default states its reason. | Convention: compare rendered alternatives. |
| Design vocabulary | Name the technique: pop-in, stagger, morph. | Convention: a design names the effect. |
| Comparative prototyping | Compare materially different alternatives live. | Convention: record the decision. |
| Representative performance | Measure on slow terminals and phones too. | Convention: no rendering performance test. |
| Mobile interaction integrity | Hover only where it exists; never disable zoom. | Convention: the website's own repository checks it. |
| Adversarial UI testing | Feed empty, huge, Unicode, hostile and disconnected cases. | `src/cli/swarm_view/tests.rs`, `tests/coordinator/redteam_cli.rs`. |
| Independent design review | Someone who didn't build it performs the task. | Convention: record what they saw. |
| Human creative judgment | Agents produce alternatives; a person decides taste. | Convention: record the decision. |
| Before, after and why | A design finding states all three. | Convention: a finding lacking one goes back. |
| Accumulation of details | Consistent timing, focus and wording add up. | Convention: review the whole journey. |

On the website and dashboard (owner, 4 December 2026, [SRC-001](engineering/sources.md#registry)): interface motion under 300 ms, modals up to 500 ms, exits shorter than entrances, popovers from scale 0.95 at their trigger.

## Multi-agent execution

| Principle | Meaning and application to LangSpan | Acceptance criterion |
| --- | --- | --- |
| Useful parallelism | Size the crew to ready, independent tasks. | Convention: no tool counts ready work. |
| Critical path | Clear a shared blocker before fanning out. | Convention: record the blocker. |
| Role separation | One lead dispatches; workers take bounded pieces. | Convention: a person checks `.claude/agents/lead.md`'s tools when they change. |
| Externalized shared state | Ownership and progress live in the coordinator, linked by IDs. | `tests/swarm/swarm_control.rs`. |
| Contention-aware coordination | Short, expiring claims; accept results only from the current claim. | `tests/land/landing.rs`. |
| Isolation and integration | Always verify the combined tree. | `tests/land/landing.rs`. |
| Partitioned diagnosis | Narrow a failure against a trusted reference, then check the whole. | Convention: record the reference. |
| Adaptive decomposition | Split only into subtasks with their own checks. | Convention: record each check. |
| Checker-driven completion | Done means an independent check passed on the exact tree. | Convention: report the check and tree. |
| Model capability | More workers don't fix a model that can't do the piece. | Convention: pilot before scaling. |
| Marginal economics | Add a worker only while it pays for itself. | Convention: report cost per accepted task. |
| Bounded delegation | Limit depth, fan-out, budget and time; a looping session is stalled. | Convention: state the limits in the brief. |
| Human judgment bottlenecks | Ask a person only for a decision or sign-off. | Convention: record the owner. |
| Deterministic routing | Code routes events on fixed conditions before any model reads them. | Convention: list each source and its rule. |
| Cache-stable context | Keep sent context and the tool list unchanged within a session ([rules](../.agents/skills/performance-engineering/references/prompt-cache.md)). | Convention: report cache reads and writes per run. |
| Machine budget | One checkout and build cache; about one heavy build per three cores. | Convention: enforcement pending in [#1249](https://github.com/Langspan/LangSpan.dev/issues/1249). |

## What must not be split

A change that splits one of these needs an ADR: `decide` and `apply` in `langspan-core`, the single `Event` and `State` types, `commit_with_snapshot` in `src/store.rs`, and the frozen protocol shape functions in `src/protocol.rs`. Convention: a second entry point can appear under any name, so reviewers hold it.
