# Engineering catalog

The index of LangSpan's engineering knowledge. You can give an agent a short,
ambitious objective, and this page routes it to the methodology that carries
it out. Each principle has one definition, which this page links to. Each
methodology is a skill, which loads only when a task needs it.

`scripts/knowledge-check.py` checks this page against the principles, the
skills and the sources, and writes the [coverage matrix](coverage.md) from
them. [Maintaining the knowledge](maintaining.md) says how to add a source, a
principle or a skill.

## Priorities

These apply to every task, in this order. A lower priority never overrides a
higher one. `AGENTS.md` repeats this order in one sentence; change both
together.

| Priority | Kind | Rule |
| --- | --- | --- |
| P0 | Inviolable | Preserve correctness, security, data integrity, authorization, privacy and supported behavior. Never bypass Git, CI or admission controls. |
| P1 | Assurance | Set an independent acceptance check before a material change. Keep tests honest. Report evidence as observed, including failures, skipped work and gaps. |
| P1 | Accountability | Respect decisions and approvals that belong to people. Agreement between agents is neither proof nor approval. |
| P1 | Scope | Work on the authorized objective. Challenge the approach where useful, but don't widen function, spend or access without authorization. |
| P2 | Engineering defaults | Prefer the simplest correct implementation, one owner per rule, bounded resources, review matched to risk and loading only the knowledge a task needs. |
| P2 | Product defaults | Terminal first, keyboard first, attention first, truthful progress, accessibility and feedback with a purpose. |
| P3 | Stretch objectives | Pursue ambitious, measurable outcomes, such as 100 times faster or a class of regressions removed. A target never overrides P0 or P1. |
| P4 | Preferences | Design and implementation defaults have reasons. Document a justified exception. |

## The improvement loop

Every skill below runs this loop at the depth its task needs:

1. Establish a reproducible baseline.
2. Define acceptance criteria that someone other than the implementer can check.
3. Protect correctness and the existing behavioral contracts.
4. Investigate from first principles: source, raw measurements, events and reproducible failures.
5. Challenge the architectural assumptions.
6. Generate competing hypotheses.
7. Run one experiment at a time.
8. Measure, and verify the result independently.
9. Keep what improved and record what was rejected.
10. Continue past the first failed approach, within the authorized budget.
11. Seek counterexamples and adversarial evidence.
12. Report the achieved outcome, its limits and the remaining opportunities.

Activity is not progress, a passing check is not correctness, and a finished
task is not delivered value. Never weaken a test, change a benchmark's
workload or denominator, redefine success or remove required behavior to
reach a target.

For substantial work, report these items, scaled to the risk:

- the objective and the baseline;
- the constraints, hypotheses and methods;
- the exact candidate revision;
- the experiments, rejected ones included;
- the verification commands with executed, failed and skipped counts;
- the independent challenges and the responses to them;
- the accepted result, the unresolved risks and the next decision.

A routine task still needs a check, not a research program.

## Routing

Choose skills by what the objective means, not by its words. A task that spans
several disciplines loads several skills. Each host finds the skills in
`.agents/skills/`; [maintaining the knowledge](maintaining.md#how-hosts-find-the-skills)
lists where each host looks.

| Objective, for example | Primary skill | Also load |
| --- | --- | --- |
| Make this 100× faster. | performance-engineering | behavioral-equivalence, test-integrity |
| Delete half the codebase without breaking anything. | architectural-simplification | behavioral-equivalence, test-integrity |
| Turn every bug we've ever fixed into a property test. | regression-elimination | test-integrity, invariants-and-concurrency |
| Find all implicit invariants. Formally prove them or find counterexamples. | invariants-and-concurrency | regression-elimination, test-integrity |
| This command crashes or prints the wrong result. Find out why. | defect-diagnosis | regression-elimination, invariants-and-concurrency |
| Make this safe to rewrite. | behavioral-equivalence | architectural-simplification, regression-elimination |
| All tests pass, ship it. | test-integrity | engineering-review |
| Review this change. | engineering-review | test-integrity, behavioral-equivalence |
| Make CI/CD take less than a minute. | delivery-engineering | performance-engineering, invariants-and-concurrency, test-integrity |
| Make the TUI feel exceptional. | terminal-design | performance-engineering, usability-research |
| Make onboarding effortless. | usability-research | terminal-design |
| Improve the website or the demo. | web-design-engineering | product-storytelling, usability-research |
| Tell the story of this release. | product-storytelling | product-value-research |
| Prove LangSpan delivers value. | product-value-research | test-integrity, product-storytelling |
| Agents are stuck waiting. | invariants-and-concurrency | delivery-engineering, performance-engineering |
| Maximize the useful throughput of our coding agents. | multi-agent-scaling | invariants-and-concurrency, product-value-research |
| Choose ownership and fallible APIs for a Rust adapter. | rust-engineering | |
| Decide where a new domain rule, durable write and host interface belong. | software-architecture | |
| Narrow a shared response while keeping individual consumers working. | behavioral-equivalence | rust-engineering |
| Diagnose a slow event-store read under concurrent writes. | performance-engineering | |
| Review an installer write or a new subprocess boundary. | engineering-review | |
| A competitor shipped a feature. Should LangSpan invest in it? | product-discovery | |
| Turn an owner decision into dependency-aware issue drafts. | backlog-refinement | |
| Codify a lesson. Compound what we learned so we don't learn it again. | compounding | |

## Skills

Each skill carries one methodology from the improvement loop. The ID in the
second column identifies a domain skill or the original playbook from the
[knowledge system draft](sources.md#the-knowledge-system-draft).

| Skill | Playbook | Methodology |
| --- | --- | --- |
| performance-engineering | PB-PERF | Profile, hypothesize, measure and keep or reject, without weakening the check. |
| architectural-simplification | PB-SIMPLIFY | Remove whole categories of code while every supported contract still holds. |
| regression-elimination | PB-REGRESS | Mine past defects and prove each test fails on the defect and passes on the fix. |
| invariants-and-concurrency | PB-CONCUR | State safety and progress properties, then prove them or find counterexamples. |
| behavioral-equivalence | PB-EQUIV | Pin a reference and compare the candidate to it on the same inputs. |
| test-integrity | VER | Check that a green result is real: tests ran, nothing was weakened, the oracle is independent. |
| engineering-review | PB-ASSURE | Review matched to risk, from fresh context, bound to the exact candidate. |
| delivery-engineering | PB-DELIVERY | Make shipping faster with the same assurance, measured from submission to release. |
| terminal-design | PB-TUI | Make the terminal interface clear, instant and honest, tested in a real terminal. |
| usability-research | PB-UX | Observe an uncoached task and fix what misleads or slows it. |
| web-design-engineering | PB-WEB | Interaction and motion on the website, checked on real devices. |
| product-storytelling | PB-STORY | Tell a true product story from recorded evidence. |
| product-value-research | PB-VALUE | Measure accepted work and its cost, and report unfavorable results too. |
| multi-agent-scaling | PB-SCALE | Size and run several agents on ready, checkable work, within a budget. |
| rust-engineering | Domain | Implement Rust APIs, ownership and resource lifetimes within the workspace contracts. |
| software-architecture | Domain | Choose owners, interfaces and dependency direction before implementation. |
| product-discovery | Product | Compare the job, alternatives and evidence to reach an owner decision. |
| backlog-refinement | Product | Translate a decision into independent issue drafts and verifiers. |
| compounding | Engineering | Capture verified lessons at the decision or check that can prevent rediscovery. |
| defect-diagnosis | Domain | Reproduce a defect with a fast failing check, then refute hypotheses until one cause remains. |

See the [domain intake decisions](domain-intake.md) for the evidence behind these routes.

The [internal product factory](../factory/README.md) connects these capabilities to existing engineering and release work.

## Principles

Each principle has one definition, in the page its row links to. An ID never
changes or disappears. To retire a principle, mark it superseded on this page
and name its replacement. The source column refers to the
[source registry](sources.md).

| ID | Principle | Defined in | Source |
| --- | --- | --- | --- |
| UX-001 | Coyote time | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| UX-002 | Hitstop | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| UX-003 | Impact frame | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| UX-004 | Perceived latency | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| UX-005 | Optimistic UI | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| UX-006 | Graceful degradation | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| UX-007 | Progressive disclosure | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| UX-008 | Information scent | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| SYS-001 | Liveness | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| SYS-002 | Deadlock freedom | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| SYS-003 | Linearizability | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| VER-001 | Vacuous truth | [engineering standard](../engineering-standard.md#engineering-and-product-principles) | SRC-003 |
| EXE-001 | Ambitious objectives | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-002 | Hill climbing | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-003 | Empirical verification | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-004 | Research persistence | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-005 | Adversarial verification | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-006 | Architectural leverage | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-007 | Constraint preservation | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-008 | Historical regression mining | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-009 | Invariant discovery | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-010 | Constructive research assumptions | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | SRC-002 |
| EXE-011 | First-principles investigation | [engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) | REPO-001 |
| EXE-012 | Permanent defense | [engineering standard](../engineering-standard.md#every-failure-leaves-a-permanent-defense) | SRC-017 |
| EXE-013 | Codify verified lessons | [engineering standard](../engineering-standard.md#every-failure-leaves-a-permanent-defense) | REPO-006 |
| VER-002 | Independent test oracle | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-003 | Characterization testing | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-004 | Differential testing | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-005 | Property-based testing | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-006 | Mutation testing | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-007 | Test integrity | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-008 | Oracle independence | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-009 | Continuous regression detection | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-010 | Disposable implementations | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-011 | Protected acceptance criteria | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-004 |
| VER-012 | Lossless failure summary | [engineering standard](../engineering-standard.md#verification-integrity) | SRC-027 |
| DES-001 | Codified taste | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-002 | Frequency-based motion | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-003 | Instant keyboard response | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-004 | Perceptual responsiveness | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-005 | Duration discipline | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-006 | Spatial continuity | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-007 | Object permanence | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-008 | Immediate press feedback | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-009 | Motion accessibility | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-010 | Targeted transitions | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-011 | Contextual exceptions | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-012 | Design vocabulary | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-013 | Comparative prototyping | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-014 | Representative performance | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-015 | Mobile interaction integrity | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-016 | Adversarial UI testing | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-017 | Independent design review | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-018 | Human creative judgment | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-019 | Before, after and why | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| DES-020 | Accumulation of details | [engineering standard](../engineering-standard.md#interaction-design) | SRC-001 |
| REV-001 | Risk-based review | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-002 | Fresh-context review | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-003 | Review convergence | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-004 | Incremental review | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-005 | Evidence-bound verification | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-006 | Regression capture | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-007 | Independent verification | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-008 | Human accountability | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-009 | Outcome-driven engineering | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-005 |
| REV-010 | Review noise accounting | [engineering practice](../engineering.md#reviewing-agent-changes) | SRC-042 |
| TUI-001 | TUI-first | [engineering standard](../engineering-standard.md#product-experience-standards) | REPO-001 |
| TUI-002 | Keyboard-first | [engineering standard](../engineering-standard.md#product-experience-standards) | REPO-001 |
| TUI-003 | Attention-first | [engineering standard](../engineering-standard.md#product-experience-standards) | REPO-001 |
| TUI-004 | Causal storytelling | [engineering standard](../engineering-standard.md#product-experience-standards) | REPO-001 |
| TUI-005 | Purposeful motion | [engineering standard](../engineering-standard.md#product-experience-standards) | REPO-001 |
| TUI-006 | Authentic demonstrations | [engineering standard](../engineering-standard.md#product-experience-standards) | REPO-001 |
| STO-001 | Stop → Stay → Feel → Finish → Send | [engineering standard](../engineering-standard.md#product-communication) | SRC-006 |
| PAR-001 | Useful parallelism | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-002 | Critical path | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-003 | Role separation | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-004 | Externalized shared state | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-005 | Contention-aware coordination | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-006 | Isolation and integration | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-007 | Partitioned diagnosis | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-008 | Adaptive decomposition | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-009 | Checker-driven completion | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-010 | Model capability | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-011 | Marginal economics | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-012 | Bounded delegation | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-013 | Human judgment bottlenecks | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-008 |
| PAR-014 | Deterministic routing | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-009 |
| PAR-015 | Cache-stable context | [engineering standard](../engineering-standard.md#multi-agent-execution) | SRC-011 |
| PAR-016 | Machine budget | [engineering standard](../engineering-standard.md#multi-agent-execution), [EXE-012](../engineering-standard.md#every-failure-leaves-a-permanent-defense). Enforcement pending in [#1249](https://github.com/Langspan/LangSpan.dev/issues/1249). | REPO-005 |
| ORG-001 | Inverted pyramid | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-002 | Codebase as the prompt | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-003 | Restricted APIs | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-004 | Structural boundaries | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-005 | Timers as a symptom | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-006 | Code over comments | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-007 | Actionable diagnostics | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-008 | Review by evidence | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-009 | Runtime verification | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-010 | Feature map | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-011 | Executable knowledge | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-012 | Formal models for key flows | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-013 | User-facing state charts | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-014 | Verification-weighted budget | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-015 | Foundation before automation | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |
| ORG-016 | Post-release outer ring | [engineering standard](../engineering-standard.md#organic-engineering) | SRC-017 |

Three principles keep a name that differs from the draft. The draft's
names are aliases:

- EXE-003, Empirical verification: draft name "Executable success criteria".
- EXE-005, Adversarial verification: draft name "Adversarial collaboration".
- EXE-007, Constraint preservation: draft name "Behavioral preservation".

EXE-011 and STO-001 have no ID in the draft. They come from the earlier
standard and the storytelling framework.

ORG-001 to ORG-016 are Lauren Tan's organic engineering recommendations
([SRC-017](sources.md#registry)). Her talk also supports EXE-012, VER-005,
DES-016, REV-005 and EXE-009, which already said the same thing.
