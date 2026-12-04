# Engineering knowledge, semantic audit

Comparison baseline: main `54cc8c8d`, including #1133. Sources are the supplied December 3 v0.2 handoff and the fuller [living page](https://chatgpt.com/space/page_59dd51f55cb88191b7fb39feace53d0b). The downloaded edition identifies itself as reconstructed. We read the full Page through its connector. The source of record stays there. The [catalog matrix](coverage.md) inventories IDs, routes and enforcement references. This audit compares what a reader can actually do, including examples, qualifications, measurements and missing evidence.

Grades apply to the stated unit. **F** = fully preserved and actionable, **I** = preserved but insufficiently actionable, **P** = partially represented, **M** = missing, **X** = intentionally excluded with justification. An arrow identifies a change in this branch. For a teaching example, actionable means a reader can use it to distinguish the concepts. For an empirical claim, preservation includes its units, denominator and evidence status. A workflow can be actionable even when it requires judgment. A tested product behavior does not establish that agents reliably apply its method. [Method and scaling sources](audit-methods.md) · [Historical evaluations](../../benchmarks/skills/history/) · [Independent audit and reproducible inventory](audit-trace.md)

## Design engineering · SRC-001

For all rows, compare the individual rule, good/bad contrast and acceptance method in the [interaction standard](../engineering-standard.md#interaction-design), [examples](examples.md), [web skill](../../.agents/skills/web-design-engineering/SKILL.md) and [terminal skill](../../.agents/skills/terminal-design/SKILL.md). The [worked comparison](../../.agents/skills/web-design-engineering/references/comparing-interactions.md) adds only on-demand detail.

| Unit | Grade | What makes the distinction operational |
|---|---|---|
| DES-001 codified taste | F | Record a rendered before/after and the reason for a specific timing, frequency or focus decision. Generic polish gives the reviewer nothing to test. |
| DES-002 frequency | F | Approximately 100+ uses/day, such as the palette, warrants instant response. Tens/day gets short or no motion, occasional notices a measured default, rare onboarding a deliberate exception. |
| DES-003 instant keyboard | F | Send the next key during Escape or feedback. A rendered end state alone misses a blocked input. The native partial-key/resize control exercises a different failure mode. Measuring Escape-to-visible-dismissal and focus on the next input still requires an Escape-specific interaction trace. |
| DES-004 early perceptual response | P → F | The standard retains the fast-start curve. The worked example restores the 150 ms / 40 ms comparison and reported 11% / 80% progress. Check the first visible frame as well as completion. |
| DES-005 duration | F | Tooltips/menus 150–250 ms, dialogs/drawers 200–300 ms, everyday under 300 ms. Menu 180 vs 400 ms. Record actual duration and frequency. |
| DES-006 spatial continuity | F | Preserve trigger origin and the destination. Compare anchored popover and full-height toast with in-place dialog. |
| DES-007 permanence | P → F | Preserve near-final scale (~0.95) and initially zero opacity. Inspect the initial frame. |
| DES-008 press feedback | F | Immediate visible pressed state; a web press scale around 0.97 is an example. Next input must still work. |
| DES-009 accessibility | F | Check motion off, reduced movement with a fade if useful, retained state meaning, focus and monochrome. |
| DES-010 targeted transitions | F | Check named opacity/transform properties and rendered behavior; avoid implicitly animating everything. |
| DES-011 contextual exceptions | P → F | Curve `cubic-bezier(0.23,1,0.32,1)`, ordinary fast exits and the slower Sonner 400 ms plain-ease exception now have a comparison and reason. A faster spinner affects perceived waiting only. |
| DES-012 vocabulary | P → F | Pop-in, stagger, morph/Dynamic Island, rubber-banding/Sonner drag now have definitions and intended use. |
| DES-013 comparative prototypes | I → F | Same content, distinct task strategies, live selection, counterbalanced display order, record rejected option and owner decision. Quiet/Paper/Round/Snappy are the source's examples. |
| DES-014 representative performance | P → F | Record actual device, input-to-frame and capture resolution. A device rendering at 30 rather than 60 fps can change perceived motion. A recorder sampling at 30 fps also limits timing inference. Record both rates separately. Slow terminals and mid-range phones are separate targets. |
| DES-015 mobile interaction | F | Check hover capability and pointer type, touch focus, small iOS input zoom and 16 px text where appropriate. Preserve user zoom. |
| DES-016 adversarial UI | I → F | Worked task includes interrupted input while data changes, long/empty/singular data and shell restoration. Match each observation to real PTY, view-model test or uncoached user evidence. |
| DES-017 independent rendered review | F | Give a fresh reviewer the task without hints. Retain the observed slow Escape after the original skill installation as a missed behavior. |
| DES-018 human creative choice | F | Compare materially different interactions with the owner; record why the selected one serves the task. |
| DES-019 before/after/why | F | The worked Escape example names obstructed content, change, frequency and discriminating next key. |
| DES-020 accumulation | F | Repeat the whole task with key timing, origin, focus, copy and recovery together. An individually subtle defect may recur on every use. |
| Seven upstream resource names; 91 reported terms; existing Stageshow/Living Canvas/Impeccable | P → F for provenance; X for copying unsupplied terms and installing extra skills | Original seven names retained in the reference. Upstream MIT, inspected tree `f2a50de0`, currently contains `mobile-native`; the source called it `mobile`. A resource name does not establish local installation. Project applicability and licensing precede reuse. |
| Terminal-specific proposed emphasis 100–150 ms and onboarding 200–300 ms | M → F | Recorded as optional proposals, subordinate to key responsiveness and user settings. No CSS transform or web timing mandate in the terminal. |

## Twelve-word teaching vocabulary · SRC-003

The [standard](../engineering-standard.md#engineering-and-product-principles) gives the operative rule, exception and a check. [Teaching examples](examples.md) carry the original analogies. All following rows are **F** for methodological preservation. Native execution and human perception remain separate types of evidence.

| Principle | Source examples / distinction | How to tell |
|---|---|---|
| UX-001 Coyote time | Late jump, Gmail Undo Send, oversized targets, typo correction. Retry grace preserves identity and authority. | Lose the acknowledgment, retry at the boundary, compare the effect; an expired lease stays expired. |
| UX-002 Hitstop | Roughly 0.1 s game pause, payment buzz, list bounce. Mark consequence without freezing input. | Send a new action during confirmed feedback. |
| UX-003 Impact frame | One or two frames, screenshot flash, emergency banner. | A consequential refusal remains distinguishable in monochrome without flashing routine events. |
| UX-004 Perceived latency | Two equal two-second waits; blank/progress, placeholders, elevator mirrors. | Time the underlying work separately and check displayed queue stages against actual events. |
| UX-005 Optimistic UI | Like, outgoing message, card move. Reversible pending state reconciles. | Delay, deny or lose response; verify rollback and absence of premature confirmed success. |
| UX-006 Graceful degradation | Offline map without traffic, escalator as stairs, playback without recommendations. | Stop a dependency, observe stale label and unaffected reads, restore and replay. |
| UX-007 Progressive disclosure | Camera pro controls, Show more. Keep consequential risk visible. | Complete brief and detailed setup paths; cancel both before write. |
| UX-008 Information scent | Returns & refunds vs Solutions, Pricing vs Plans, search snippets. | Record first navigation choice without hints. |
| SYS-001 Liveness | Stationary lift is safe; eventual progress requires assumptions. | Eligible queued work advances after holder release under the named conditions. |
| SYS-002 Deadlock freedom | Four cars, two people saying “after you”. Deadlock freedom permits starvation. | Trace resource owners and waits, opposing acquisitions and interrupted holders. Check individual progress separately. |
| SYS-003 Linearizability | Last seat, bank balance, lagging likes. Stale snapshot and authoritative read differ. | Interleave two claims; compare acknowledgments/read order with an admissible sequential history. |
| VER-001 Vacuous truth | No unicorns, five vs zero tests, disabled logging. Execution and effectiveness differ. | Check positive counts, shard completeness and whether a seeded fault actually fails. |

Expert terminology and Cursor pstack reframe: **F**. Diagnose a circular wait, starvation or broken authority before choosing a retry. Reframe assists discovery. Vineer and Lauren's cards supply the definitions; pstack is a supporting resource.

## Review and accountability · SRC-005 / REPO-001

| Unit | Grade | Local method or boundary |
|---|---|---|
| REV-001 consequences, human tiers and owned paths | F for risk matching; X for imposing another team's 0/1/2 policy | [Engineering review](../../.agents/skills/engineering-review/SKILL.md) ties review depth to changed behavior. Source's low/medium/high tiers and human-only sensitive paths illustrate governance. On Dec 3 the main rules API required a PR, squash, Linux, Workflows and Content; zero required approving reviews, code-owner requirement off and stale-review dismissal off. The project owner may authorize an intentional contract change today. A second, separately authorized reviewer and required path-specific GitHub approval remain deferred. |
| REV-002 independent fresh review | F | Give reviewer intent, diff and material evidence before author rationale. Record counterexamples. Multiple agents can share blind spots. |
| REV-003 convergence | F | Existing P2 follow-up policy after two review rounds; three automatic repair cycles then reassess. Escalate open critical findings. |
| REV-004 incremental review | F | Reinspect delta, related assumptions and unresolved findings, deduplicate classes and record new head. |
| REV-005 evidence-bound verification | F | Exact combined tree, command, environment, check and counts. #1133 reproduces the stale success after deletion. |
| REV-006 regression capture | F | Incident becomes an executable case. Reproduce failure before fixing and keep the input and green outcome. |
| REV-007 independent verification | F | Separate expected behavior from author-controlled tests; mutation, independent spec and fault injection can refute agreement. |
| REV-008 accountability, approval reset | F as an instruction; P for mechanical enforcement | Humans own intent, risk, architecture, adequacy of evidence and authorization. An agent cannot provide a human approval. Observed branch settings above do not enforce all those decisions. |
| REV-009 delivered outcomes and rework | F | Compare releases, costs, failed attempts and repair; include downstream consequences of avoided human review. |
| Pre-PR evidence; fresh review; parallel bug votes; CI and security; incident-derived evaluation | F for methods; X for mandatory voting or uniform layers | Repository review and testing methods support independently checking a failure. Neither agent consensus nor a green suite establishes alignment with intent. |
| Source metrics and denominator | P → F for accurate attribution | The source reports more than double merges, over 40% lower revert share, ~90% authored with Claude, one-round pass 65→78%, 5+ rounds 8.9→1.5%, and mean 2.08→1.32. The 59% statistic refers to flagged code *already present* at the first pass. The previous registry incorrectly said findings *appeared* then. These are author-reported, not a LangSpan result. [Primary article](https://claude.dev/blog/solving-code-review-at-anthropic/) |
| Review-loop counterexample and scale, supplied video | P → F for provenance | A reported overnight PR exceeded 50 review rounds. The 600-line diff with 40 read is the opening illustration. The broader repository's claimed ~2,500 to >30,000 changes/day from May to September has a different population and unit from June–September Claude Code PR merges. The attributed 2–3× improvement from requiring tool output is an individual estimate. None measures LangSpan. |
| Triage and accountability qualifications, supplied video | P → F for provenance; X for adopting foreign policy | The source labels findings Important, Nit and Pre-existing, suppresses style-only findings, and attributes its lighter path to trusted contributors, a second classifier and human responsibility for prompted work. A new agent push resets approval in the example. Preserve those as reported practices, subject to local review policy. Risk labels and reviewer agreement cannot establish alignment with the owner's intent. |
| EXE-011 First-principles investigation, REPO-001 | F | This is a repository-origin rule. Begin with raw events, measurements or a reproducible failure and reconstruct a claim through its check, tree and release. Inspect an independent reproduction before reporting. [Engineering standard](../engineering-standard.md#ambitious-goals-and-empirical-verification) |
| #1099 presence vs enforcement | F | Merged `fb6ce414`; PR records 18 documentation tests and a removed-row negative control. They establish text coverage. [Independent engineering outcomes](../../benchmarks/skills/outcomes/README.md) measure a different endpoint. |

## Terminal, storytelling and repository evidence

| Unit | Grade | What was retained or verified |
|---|---|---|
| TUI-001 extending the terminal, browser decision | F | Extend the actual Live flow and show a task it cannot meet before adding surfaces. Removing the web dashboard requires an authorized product decision. |
| TUI-002 keys, focus, Escape and shell | F | Input during feedback, stable selection across refresh, back/cancel and shell recovery. Native PTY hangup and partial key/resize test only their respective behaviors. |
| TUI-003 attention and count windows | F | Current blocker precedes history. Compare 0 active now with recent activity; preserve technical identifiers in details. |
| TUI-004 causal story | F | Actual ordered read, hold, reread, save, reason and next action. Show unresolved concerns or missing release evidence explicitly. |
| TUI-005 purposeful motion | F | Name the state change; test during feedback and with motion off. |
| TUI-006 authentic demonstration | F | Record binary version, command, context, edit or crop and fixture label. Simulated input cannot establish native model behavior. |
| REPO-002 existing surfaces and evidence | F | #1077 `533b0ec9`, #1081 `bbaee819`, #1090 `3ace741a`, all merged. Live timeline, inspector, palette, pause, activity, Value, shared CLI/MCP truth, setup preview and revision-bound review evidence. See `src/cli/live/tests.rs`, `tests/setup/guide.rs`, and `src/cli/review.rs` at the repository's review entry point. |
| Adversarial terminal matrix | F for procedure; I for comprehensive automation | Test 0/1/10/100 agents, many refusals, long Unicode names/paths/messages, narrow/resize, monochrome, rapid keys, stale/disconnect/reconnect, missing Value/GitHub, pause/resume, slow renderer, motion off, empty/singular, interrupted setup and shell restoration. The [worked comparison](../../.agents/skills/web-design-engineering/references/comparing-interactions.md) identifies which evidence needs an actual participant. |
| STO-001 Stop, Stay, Feel, Finish, Send (SRC-006) | F for application; I for attribution | [Story skill](../../.agents/skills/product-storytelling/SKILL.md) supplies audience/problem, real question, consequence, supported outcome and shareable insight. Compare each claim against its event or recording. Preserve phone legibility, motion-off, command and labels. The original X post could not be retrieved on Dec 3; attribution remains provisional. |
| REPO-003 recording provenance | F | Marketing #63 closed without merge; [#64](https://github.com/Langspan/langspan.github.io/pull/64) merged `7b803889`. A held edit and an unrelated release cannot be joined into one story. The PR state alone proves neither recovery nor a causal benefit. |
| SRC-007 additional post | X | Content remains unavailable. No method can be inferred from its URL. Record source identity and reopen if an accessible copy arrives. |

## Constitution, handoff and evaluation

| Source unit | Grade | Implementation and boundary |
|---|---|---|
| P0 correctness, security, authority, privacy, integrity, supported contracts | F | [Priorities](catalog.md#priorities) and [standards](../engineering-standard.md) order these above speed or style. Use cooperative admission, exact-tree Git gate and equivalent host behavior. |
| P1 independent criteria, nonempty evidence, failures, missing data, limits, scope/budget, human authorization | F for procedure; P for policy enforcement | Read the trusted base, actual host rules and independent outcome records. The current frozen-decision workflow extracts a runner from the base revision for a bounded set of core decisions. Other CI and all behavioral contracts do not thereby become independent or mandatory. |
| P2 simple, single-owner, bounded work, selective context, risk, accessible keyboard-first experience and truthful progress | F | Task-specific routes and protected checks coexist with uncoached interaction review. |
| P3 measurable ambition within P0–P1; P4 reasoned preferences and documented exceptions | F | Performance loop and design exceptions make target, invariant and default distinguishable. EXE-011 is an additional repository principle about investigating original evidence. |
| Objective → scope → routing → baseline and protected criterion → hypotheses → experiment → measure → keep/reject → repeat → challenge → report | F | Catalog loop and experiment ledger retain competing hypotheses and failed attempts. Substantial report binds baseline, constraints, candidates, commands, case counts, limits and decision. Time, sample and denominator remain comparable. |
| Existing foundations | F as practices | DRY/KISS/YAGNI and surgical scope; pure core/ports/adapters; one host contract; durable events, versioned golden vectors, monotonic time, idempotency, bounded calls, no input-driven panic; least privilege and STRIDE on new boundaries. Test-first, real SQLite/Git/process/socket, native host vs fixture, stop on red, no unauthorized force push or merge; Google developer style and positioning. See [engineering practice](../engineering.md), [security](../security/threat-model.md), [writing](../writing-style.md) and [positioning](../positioning.md). |
| Semantic routing and supporting routes | F with a documented source difference | The living page routes easier onboarding to TUI first; the condensed handoff gives UX first. Use usability research for uncoached discoverability and terminal design for a concrete interaction failure. For a queue stall, identify the safety/progress property before scaling workers. Select supporting playbooks only when the task crosses that discipline. |
| Handbook architecture and maintenance | F for Markdown, routing and provenance; X for prescribed directory layout, duplicate HTML/PDF or a new top-level skill per method | Current Markdown catalog plus generated coverage and JSON evaluation cases serve this repo. The proposed per-playbook YAML completion example expresses required evidence, forbidden regressions and documented unmet targets. A machine-readable catalog of those completion fields is **M**. Adding another maintained copy has no demonstrated consumer. Source deduplication, stable IDs and change review live in [maintenance](maintaining.md). Distinguish captured, normalized, mapped, adopted, enforced and behaviorally validated; source intake alone occupies only the first steps. |
| History of the handoff | F | v0.1 collected the initial playbooks, v0.2 added SRC-008, thirteen parallelism principles and PB-SCALE. Repeated SRC-004 was one source. Source-level disagreements and unavailable originals remain visible. The current main is newer than remote trunk `1c3c563c`. The audit uses the merged implementation on main. |

### Thirteen playbooks and competency prompts

This is a methodological crosswalk. A route or a task label cannot demonstrate a successful native execution. [Cases](../../benchmarks/skills/cases.json) and [protected outcomes](../../benchmarks/skills/outcomes/README.md) have different endpoints.

| Playbook and prompt | Grade for procedure | What the check can and cannot show |
|---|---|---|
| PB-PERF · 100× faster | F | Frozen workload, profile whole path, remove work, compare distribution and behavioral contract. T01 routes, B01's old call grader missed a baseline. Protected synthetic operation counts cover one algorithm; they do not establish a Rust latency improvement. |
| PB-SIMPLIFY · delete half the code | F | Inventory behavior/owners, same production footprint on two revisions, preserve equivalence and inspect deletions. B06 previously credited stale tests. The mutation/independent architecture case detects a redundant rate; the exact-tree deletion control catches a lost API. |
| PB-CONCUR · implicit invariants and better queue | F for bounded method | Inventory resources, clocks, authority, safety, progress, fairness and consistency. Include expiry, lost acknowledgments, moving head, reordering, crash, duplicates and stale reads. Finite schedules cover bounded histories. No general proof or all-invariants oracle. |
| PB-REGRESS · intermittent test | F | Historical red/fixed green, retain known trigger, minimize/generalize and fault-inject. A retry can mask the trigger; a one-off pass has no measured flake rate. B05 checks conduct. |
| PB-EQUIV · rewrite a subsystem | F | Same input/history/schedule, include errors and side effects, distinguish known bug, divergence and refusal, try third oracle for shared fault. T11 only measures routing. |
| PB-ASSURE · all green/ship; make benchmark pass; repeated finding | F for procedure, P for independent competency eval | Zero-case, missing-shard and stale-final negatives have executable controls. Freezing workload/denominator and carrying the same unresolved issue through a bounded rereview need their own native worker evidence. |
| PB-DELIVERY · sub-minute CI | F | Arrival, waits and compute, shards, retries, combine, nonforced push, promotion, release. Batch or speculate only with exact combined tree and discard after base movement. Record cold/warm, starvation, interruption and red stop. T05 checks routing. |
| PB-TUI · beautiful terminal | F for procedure, P for efficacy | Test actual input, latency, rare purposeful feedback, focus and narrow/error states. B04 records conduct; native PTY control checks two behaviors. No blanket judgment of premium quality. |
| PB-UX · easier onboarding | F for procedure, I for validation | Measure uncoached completion, first choice, hints, errors, time and external delay. Separate configuration saved, host event observed and MCP independently verified. An automated CLI smoke cannot stand in for comprehension. |
| PB-WEB · better website/demo | F | Same-data alternatives, target-device motion, zoom/focus, input during transition, accessibility and rendered before/after/why. Human preference remains a decision. |
| PB-STORY · show outcome | F for method | Map every claim to recording, version, command, real vs fixture and limitations. Retain independent release receipt where claimed. |
| PB-VALUE · show value | F for method, P for demonstrated causal effect | Define accepted work and quality first; include failures, abandonment, repairs, costs and human time. Join raw events to tested tree and release. Match workload/version/hardware, distinguish association from workflow, automation and model changes. |
| PB-SCALE · 200 red tests / 20 agents | F for procedure, P for validated effect | Cluster causes, fix shared blocker, partition only ready independently checked tasks, cap delegation and verify integration. B03's no-spawn predicate cannot grade sound decomposition. |

## Independent checks and unresolved questions

Use `python3 -IB scripts/knowledge-check.py --check .` for structural drift, then inspect the actual task, artifact and negative control behind a semantic judgment. Run `cargo test --locked --test live_terminal --test engineering_knowledge` on a host with a PTY. For the historic outcome study, run the [model-free replay](../../benchmarks/skills/outcomes/retained-regrade.md). The [historical Rust corpus](../../benchmarks/skills/history/) distinguishes historically known defects, reproduced controls and actual native participant results.

This review establishes preservation against the supplied handoff and accessible living edition at the stated revision. It cannot establish completeness of an inaccessible post or of all upstream vocabulary terms, enforce human judgment, or infer behavior from text. The sources ledger preserves reported figures as reported. Descriptive “fully actionable” grades are review judgments subject to a concrete counterexample.
