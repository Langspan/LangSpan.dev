# Semantic audit of engineering methods and multi-agent scaling

Review boundary: main at `54cc8c8d`, compared with sections 4.2, 4.3, 4.8, 6 and 7 of the owner's living collection v0.2 (3 December 2026). The local UTF-8 copy with one terminal line feed has SHA-256 `b6676324ebff41dd3d65463e8faa80fc45fab5dc40ac012d3cba427d2f04193a`. These grades describe what a worker could recover and act on **before this audit**. A code or evidence link identifies the scope of a check; it does not certify an external source claim. The source transcripts and their attribution are indexed in the [registry](sources.md).

| Grade | Meaning in this matrix |
| --- | --- |
| F | Fully preserved and actionable |
| I | Preserved but insufficiently actionable |
| P | Partially represented |
| M | Missing |
| X | Intentionally excluded, with justification |

## SRC-002: ambitious execution

| Source atom | Grade | Where it survived, what is missing or what to do |
| --- | --- | --- |
| EXE-001, stretch objective | F | The [performance playbook](../../.agents/skills/performance-engineering/SKILL.md) freezes the target, measures the limiting path and reports the achieved change. A 10% gain on a 100× objective leaves a measurable gap. |
| EXE-002, hill climbing and escaping a local maximum | F | The performance loop retains rejected trials and switches architecture at a plateau. The [experiment ledger](../../scripts/experiment-ledger.py) records the comparison. |
| EXE-003, executable success criteria before editing | F | The performance and [simplification](../../.agents/skills/architectural-simplification/SKILL.md) routes require a pinned baseline, runnable contract and fixed denominator. A changed criterion needs a recorded decision. |
| EXE-004, research persistence within budget | F | The performance stop rule distinguishes a genuinely different design from another repetition. Record the failed approach, remaining budget and reason to stop. |
| EXE-005, adversarial challenge | F | The performance playbook asks a fresh reviewer to challenge workload and oracle; [engineering review](../../.agents/skills/engineering-review/SKILL.md) requires concrete findings. A second model using the same oracle can share its blind spot. |
| EXE-006, architectural leverage | F | The performance method names subprocesses, repeated I/O, polling and serial waits. Compare the end-to-end result after removing a category of work. |
| EXE-007, preserving contracts | F | The [equivalence playbook](../../.agents/skills/behavioral-equivalence/SKILL.md) compares stored state, side effects, exit codes, and refusals as well as positive outputs. |
| EXE-008, mining historic failures | P | The [regression playbook](../../.agents/skills/regression-elimination/SKILL.md) inventories a bounded history, runs defective and repaired revisions, and generalizes to a property when meaningful. Its stopping instruction could abandon independent defects after one missing reproducer. This change keeps the unverified row and continues. |
| EXE-009, discovering invariants, proof or counterexample | I | The [concurrency playbook](../../.agents/skills/invariants-and-concurrency/SKILL.md) already distinguished safety, progress, fairness and bounds. This change adds the executable interface-hold search, its separate ledger, shortest witness and the fairness assumption a stronger conclusion would require. |
| EXE-010, constructive assumption in exploratory research | F | The [examples](examples.md) identify the assumed affirmative answer as a search hypothesis. Revise or reject it on independent evidence. |
| Four original objectives | F | 100× faster → profile and repeat identical end-to-end workloads. Halve the code → freeze production-size scope and run native contract checks. Every historic bug → inventory and reproduce each or record its disposition. Every implicit invariant → identify assumptions, model bounds and residual gaps. The [playbooks](catalog.md) route these to different evidence. |
| Math prompt, first failed wave, adversarial agents, at least eight hours | F | Retained as a reported historical prompt in [examples](examples.md), including uncertainty about the problem's identity. |
| Eight hours as a standing rule or assumed proof as a result | X | The owner determines the budget. A search assumption supplies no proof and cannot authorize more compute or delegation. |
| Proposed LangSpan targets | F | The [targets and denominators](../engineering.md) cover sub-minute build/verify/land, sub-millisecond common-path p99, 100 agents with fairness, reproducible historical regressions, bounded storage/contention, 90% less hands-on review without more escaped defects, five seconds/two actions in the TUI, and verified onboarding under 60 seconds. Treat each as a proposed workload-specific target until measured. |

## SRC-004: verification integrity

| Source atom | Grade | Operational evidence and limitation |
| --- | --- | --- |
| VER-002, oracle established outside the candidate | F | The [frozen decision check](../../.github/workflows/decision-oracle.yml) obtains the base harness and vectors. The [runner](../../scripts/frozen-decision-oracle.sh) checks the emitted binary's source and actual executed counts. This covers the core decision surface. |
| VER-003, prior implementation as characterization oracle | F | [Behavioral equivalence](../../.agents/skills/behavioral-equivalence/SKILL.md) captures reference behavior, including when no adequate preexisting suite exists. Known old defects need an independent expected result before the behavior is changed. |
| VER-004, differential tests | F | Replay identical inputs and clocks, compare externally visible outcomes, normalize only contractually variable fields, retain same/refused/different and classify unsupported/unknown. An old refusal remains a recorded observation. |
| VER-005, generated properties | F | [Core properties](../../crates/langspan-core/tests/properties.rs) and [parser properties](../../tests/parser_properties.rs) offer runnable precedents. State the property, seed and case count, inspect rejected inputs, shrink the failure and replay it. A no-panic property alone cannot show intended semantics. |
| VER-006, mutation and triage | F | [Regression elimination](../../.agents/skills/regression-elimination/SKILL.md) tests a meaningful fault in an isolated copy. Separate killed, surviving, equivalent and timed-out/inconclusive mutations; preserve the reasoning for equivalence. Coverage alone cannot show that a fault would be noticed. |
| VER-007, preserving or legitimately changing tests | F | The [integrity playbook](../../.agents/skills/test-integrity/SKILL.md) distinguishes ordinary test additions, approved contract changes and weakening to obtain green. Capture the old check failing and the final check passing. |
| VER-008, correlated oracle failures | F | The equivalence playbook calls for a separately specified case, invariant or third implementation when code is shared. This audit also fixes its inverted real-request denominator. |
| VER-009, comparisons through time | I | The performance ledger preserves candidate order and failures. A continuous repository-wide differential report for every subsystem remains unestablished. Compare successive revisions on a fixed corpus; retain anomalies and observation gaps. |
| VER-010, disposable implementations | F | The equivalence method rejects a candidate when it misses the declared behavior, size or performance threshold. Retain the reference and failed candidate evidence. |
| VER-011, independent authorization | P | The base check, current owner policy and deferred second reviewer are documented. Distinct-reviewer enforcement awaits a second authorized maintainer. Local deny rules, stop hooks and CODEOWNERS without an effective required-review rule cannot supply that guarantee. [Owner decision](https://github.com/Langspan/LangSpan.dev/issues/1118) |
| Entire test suite protected as if it were an established contract | X | Ordinary test additions take normal review. Material changes to protected acceptance are governed by the owner decision. |
| Fuzzing vs generated properties vs mutation | F | [Fuzz targets and corpus](../../fuzz/README.md) seek new inputs; a property states the contract over those inputs. Differential testing compares outcomes; mutation evaluates whether an existing test detects a particular defect. Preserve seed, corpus, minimized counterexample, attempts and time bound as applicable. |
| Tool names as requirements | X | `proptest` and the repository fuzz targets are available. `fast-check`, Stryker and mutmut are examples from other ecosystems; cargo-mutants, Loom and TLA+ need a suitable task and availability check. No new project dependency follows from their mention. |
| Formal methods and scope of proof | I | The interface-hold search explores three sessions, two worktrees and three files to depth three. The separate [Kani waiter proof](../evidence/hot-path/kani/README.md) checks a symbolic deadline predicate and documents excluded state. A predicate proof cannot establish queue fairness. Concrete commands and witness expectations are now in the concurrency playbook. |
| Test harness can affect the defect observed | I | The registry retains the bundled vs isolated defect counts. When a case fails only alone, change harness context as a controlled variable, keep the same input, and preserve both outcomes. |

### Reported quantitative evidence

These are source-reported figures from the supplied collection. No external study or marketing claim was independently verified in this audit. Count units, observation windows and baselines are part of each claim.

| SRC-004 atom | Grade | Reconstruction and exception |
| --- | --- | --- |
| Existing JavaScript corpus, separated by unit | M | The registry kept the reason for leaving Claude Code in JavaScript, but omitted the inventory: 560,000 preexisting Claude Code tests, 53,578 test262 tests, 11,852 WebKit tests, 2,188 Bun **files**, 3,656 Node.js **files**. Summing tests and files would produce a meaningless total. |
| Three-way comparison | F | Existing Bun JIT, new compiler, and new compiler after TypeScript type stripping. Expected behavior should persist under the specified type transformation. |
| Per-suite same/refused/different | F | test262 49,473/1,685/0; WebKit 8,624/508/8; Node.js 2,894/81/0; Bun 1,867/15/3. These sum to 62,858 same, 2,289 refused, 11 different out of 65,158 recorded comparisons (reported roughly 65,000). Refused inputs stay in their own denominator. [Registry](sources.md) |
| Input generation and known defects | F | 49 million generated programs in five days; among 31 known defects the bundled runner exposed 12 and isolated runs exposed 27. These are different measures, and shared code can make both implementations agree incorrectly. |
| Rejected designs and final performance | P | Five attempts, four rejected. Distinguish an approximately 1 GB output, an unsound name-based shortcut, the approximately 140-agent attempt, and the approximately 50-second compile from the final under-20-second result. The reports also say roughly four times less memory, twice as fast startup and hourly comparisons. Those results apply to the stated source workload. |
| Ported tests and real-request mismatch | P | More than 100 weakened checks, about 98% of Rust tests passing, only about **one quarter matching** on real requests. The old playbook example reversed “matched” into “differed.” The registry preserved the correct direction; this change fixes the operative example. |
| Throughput moved a bottleneck | F | The registry attributes an increase from 15 to 160 PRs/day to an individual, followed by CI bottlenecking. PR count is a production rate; checked integration and queue time are distinct outcomes. |

## SRC-008: useful parallelism and its limits

| Source atom | Grade | Where the worker can act and what the grade covers |
| --- | --- | --- |
| PAR-001, ready independent width | P | The [scaling playbook](../../.agents/skills/multi-agent-scaling/SKILL.md) defines dependency analysis, but unconditionally suggested starting with three to five. A single serial blocker warrants one worker. This audit makes the default conditional. |
| PAR-002, critical path | F | Group the 200 red tests after a framework upgrade by root cause. Fix the common break, rerun, then assign distinct remaining causes. A test count is not a worker count. |
| PAR-003, role separation | F | One lead assigns scopes and independent acceptance to workers. Measure claim delay, ownership conflicts and time spent doing accepted work. |
| PAR-004, durable external state | F | Use the existing coordinator for open/claimed/blocked/verified/done and ownership. Check restart/rejoin and competing claims; a shared scratch file is insufficient. |
| PAR-005, contention and recovery | F | Short claims, bounded waits, lost-worker recovery and one authority. Verify fairness separately from safety; liveness never extends a LangSpan lease. |
| PAR-006, physical isolation and combined integration | F | Separate worktrees preserve physical domains. Run the checker on the combined candidate, including overlap, repairs and failed landings. |
| PAR-007, reference-assisted partitioning | I | The playbook names reference partitioning. The compiler example below specifies what stays known-good, what varies, and why whole-system verification remains necessary. |
| PAR-008, adaptive decomposition | F | Repartition a bottleneck only if the children have separate inputs and meaningful checkers. Verify the parent's integrated obligation afterwards. |
| PAR-009, externally checked completion | F | Protect the statement/contract identity, record the exact candidate, observe a meaningful checker pass, then verify integration. A checker for a formal statement does not certify the surrounding product. |
| PAR-010, capability before scale | F | Run a representative task on the intended model before increasing worker count. Equal worker counts and a common checker can still yield different verified progress. |
| PAR-011, marginal economics | I | The playbook required throughput and cost but lacked a numeric go/no-go example. The new worked example compares elapsed speedup, efficiency and cost per accepted change at the same verified output. |
| PAR-012, bounded delegation | P | The source calls for fan-out, depth, time, budget and stop conditions. The prior playbook prohibited recursion outright. The revision requires explicit ceilings, an accountable owner and a stop condition before further delegation. It grants no additional authority. |
| PAR-013, human judgment | I | The original escalation rule named subjective work. The new checkout example gives design ownership to one person and permits bounded comparative prototypes for a specified question. |

| SRC-008 reported example or figure | Grade | What the original index retained and what the fuller record adds |
| --- | --- | --- |
| Formalization scale and model comparison | P | About 1,000 agents and 29 hours survived. The collection also reports early Claude Fable 5.2 completing a Lean formalization of Fermat's Last Theorem while Opus 5.5 reached 26% by hour 18 and barely progressed by hour 30 with the same checker. Distinguish formalization of a known theorem from discovering a new proof. |
| External task ledger and initial decomposition | M | A lead reportedly created five shared database tables in ten minutes, divided work into 60 pieces with crews of 16–17 and separate computers/branches. An earlier dozen-agent attempt lacked external task state. The engineering lesson is durable ownership, not a prescribed database schema or headcount. |
| A serial proof obligation | M | Around hour 18 roughly 750 agents faced one blocking piece. Repartitioning reportedly produced 2,418 subtasks. A graphic at hour 21.7 showed 546 written and labeled Langlands–Tunnell. These are progress counts at different times, not accepted integrated work. |
| Formal checker and peer review | P | Lean reportedly checked submitted proofs against their statements; the source said peer proof review was unnecessary there. Preserve checker assumptions and statement identity. Omitting human review for general software is **intentionally excluded**. |
| Cursor shared lock | F | The reported 20 workers achieved throughput of two or three workers, with long-held or forgotten locks. Planner/worker roles and short recoverable claims were the proposed correction. |
| Carlini compiler partition | P | Sixteen agents hit the first Linux kernel build defect. Compile most files with known-good GCC, assign different file subsets to the candidate, record which subset fails and require a full candidate integration afterwards. |
| Bun 140-agent attempt | F | Cross-reference SRC-004. The highly parallel attempt was among the rejected designs; the final candidate has separate evidence. |
| Recursive review incident | P | The registry kept 708 agents, 68 million tokens and no final report. The collection adds roughly nine hours, 45% of a weekly Ultra limit and three reviewers recursively assigned per finding. This is a reported incident, not a general host cost model. [Reported incident](https://github.com/anthropics/claude-code/issues/112458) |
| Controlled comparison and host recommendation | P | Four agents reportedly took about half the wall time and twice the total compute of one on the cited benchmark. Three to five is an experimental host starting suggestion needing current verification and authorization. Neither figure establishes a LangSpan scaling law. |
| Accepted-work denominator | F | Compare matched scopes using accepted combined work/hour and work/token or USD. Include initialization, queue wait, ownership contention, duplicate fixes, review and integration. The hidden-grader [pilot](../../benchmarks/skills/outcomes/results/2026-12-03/README.md) measures task quality and separates unknown USD. It did not vary swarm size. |

## Playbook decisions

| Matched source playbook | Grade | Operational pointer and remaining boundary |
| --- | --- | --- |
| PB-PERF, PB-SIMPLIFY | F | The respective skills freeze workload/size boundaries, profile the limiting path, compare alternative designs and restore behavioral checks. Keep native-host behavior and failed trials, including a smaller design that fails the contract. |
| PB-CONCUR | I | Now linked to a concrete bounded search and a separately scoped symbolic proof. With a liveness claim, record fairness, timing and excluded schedules in addition to the model's safety result. |
| PB-REGRESS | P | The historical inventory survives. The fix distinguishes a missing reproducer from the disposition of all other cases. |
| PB-EQUIV, PB-ASSURE | P | Expected behavior, unsupported outcomes, fresh independent review, exact-tree evidence, mutations and owner decisions survive. A reversed real-request example was corrected. A required second-reviewer identity is deferred. |
| PB-DELIVERY, PB-VALUE | F | Separate gate compute from queue, retries, fetch, promotion and release. Preserve denominators, actual commit/tree identity and confidence limits. A faster agent response alone does not demonstrate faster verified release. [Delivery method](../../.agents/skills/delivery-engineering/SKILL.md) · [Value research method](../../.agents/skills/product-value-research/SKILL.md) |
| PB-SCALE | P | The conditionally sized swarm, reference partition, numeric cost comparison and bounded-design exception above make the original heuristics usable. The effect of adding workers remains workload-dependent and requires a measured local comparison. |
