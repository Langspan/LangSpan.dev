# Demonstrate the engineering operating state

**Owner objective, 6 December 2026.** Reach and demonstrate Lauren Tan's engineering operating state in LangSpan. Agents repeatedly produce, verify and deliver useful changes. The codebase and tools supply the routine discipline that the owner supplies today. People still choose the work, decide changes of contract and review the result. [Organic engineering](../engineering-standard.md#organic-engineering) · [Mission measures](../mission.md#what-success-means)

## What completes each priority

| Priority | Completion evidence | How to measure it |
| --- | --- | --- |
| 1. Keep delivery working | A candidate containing accepted work clears the broken checks, passes the required proof and reaches a published release. A valid operation can proceed after a false refusal. | Trace each accepted issue from its reviewed range to the landed tree, promotion, release tag and published package. Count release blockers, false refusals, retries and time spent waiting. Keep failed attempts. |
| 2. Finish the engineering foundation | Each corrected component has one owner and a controlled entry point. Old paths and temporary exceptions disappear. A recurring rescue has a defense in the API, ownership rule or check that caused it. | For each move, trace callers and compare forbidden dependencies before and after. Run a planted violation and a legitimate neighbor through the same check. Count remaining exceptions and repeated rescues by class. [Module map](1297-module-map.md) |
| 3. Complete one dependable swarm workflow | A supported native crew takes a real issue from a normal checkout through assignment, implementation, independent verification, review and delivery. Another session can recover the work. | Retain the host version, claim, candidate tree, checks, review, interruption and final release receipt. Count handoffs that needed a person or a private command. [Swarm run limits](0063-slice-5-run-limits.md) |
| 4. Measure and improve | The authorized fresh comparison establishes the economics for the tested crew. Dogfooding shows where an intervention still costs time or prevents delivery. | Compare first-pass and repaired acceptances, total tokens, measured cost per accepted change, elapsed time, manual repair and false refusals by arm. Record each rescue and retest its defense on later work. [Comparison issue](https://github.com/Langspan/LangSpan.dev/issues/1325) · [Rescue log](rescue-log.md) |

## When the owner can call it reached

- **A fresh start works.** Give an agent a normal checkout, the public usage guide and a real task. Record each step another agent needs to reproduce the release. Any essential private script, unwritten instruction or coordinator relay leaves this criterion open.
- **Known mistakes meet an executable boundary.** For each rescue class, retain a failing case that reproduces the mistake and a permitted case that still works. Track classes with both results over all recorded classes. A prose reminder leaves the class open.
- **Completion identifies the actual candidate.** Match the reviewed range and independent check results to the landed tree and release contents for every counted change. Record stale, partial or missing results and the check that detects them.
- **Interruption preserves work.** Interrupt a worker and a delivery handoff, then resume from the documented state in another session. Check the owner, pending work and terminal receipt. Count lost obligations, duplicate effects and manual reconstructions.
- **Several real changes reach users with little routine intervention.** Follow consecutive real tasks through publication. Report accepted and released changes over all starts, owner interventions and minutes per change, and each rescue in the log. Report planned decisions and review separately. Give the owner the individual results to judge what counts as little intervention.
- **The comparison establishes the economics.** Use four task bundles, three repetitions and two arms, with one lead and three workers per trial. Count the first two pairs toward the 24 trials and the 20M-token ceiling. Include failures, interruptions and repair in the ledger. Report costs against independently accepted changes on the disposable target. A budget or isolation stop leaves the comparison incomplete. Release evidence comes from the real tasks above.

## Capacity and dispatch

**Proposed for owner review.** Reserve 40% for delivery and bugs, 35% for foundation, 20% for workflow features and 5% for measurement. Keep a migration owner on the next eligible foundation slice while delivery repairs run. Review allocations against actual work each tranche. The [work-mix file](../../.langspan/work-mix.json) expresses 40% bug, 40% enabler and 20% feature, with one session per area. The Value view classifies landings by commit type. Use the issue tier to account for foundation and measurement separately.

At the 6 December 22:03 Central handoff, the delivery lane has three immediate steps. Repair the tool-count check failure ([#1334](https://github.com/Langspan/LangSpan.dev/issues/1334)), resolve the macOS hook-capacity timeout ([#1305](https://github.com/Langspan/LangSpan.dev/issues/1305), following #1294), then freeze the repaired candidate and run the supervised promotion through package publication. The proof on `35f05915` failed both checks. These incident and release steps precede the first two roadmap items below. The foundation owner continues #1297 in parallel. Prioritize the recorded hook self-matches, unreachable one-shot retry and missing owner-review hold as permanent defenses. [Rescue log](rescue-log.md)

## Roadmap order on 6 December

Each open issue labeled `roadmap` appears once below. Take the first ready item in the highest eligible tier with capacity. Respect dependencies, active owners, the stop on red and the [backlog priority rule](../development-process.md#backlog). Use the listed order where evidence for a tie-break is missing. None of these 92 issues has a score in the current [WSJF file](../../.langspan/wsjf.json). A parent tracks its children's acceptance and takes no second worker for the same change. Reconcile new and closed issues when choosing another tranche. [Open roadmap issues](https://github.com/Langspan/LangSpan.dev/issues?q=is%3Aopen+label%3Aroadmap)

### Tier 1. Keep delivery working (17)

1. [#1180](https://github.com/Langspan/LangSpan.dev/issues/1180) Distinguish a defect from a cold build or unavailable machine so a correct change can proceed.
2. [#1235](https://github.com/Langspan/LangSpan.dev/issues/1235) Bind promotion on every path to the full result for the candidate tree.
3. [#1236](https://github.com/Langspan/LangSpan.dev/issues/1236) Select checks that read changed files at runtime so a docs or fixture change cannot skip its verifier.
4. [#1269](https://github.com/Langspan/LangSpan.dev/issues/1269) Hold promotion on an open trunk failure and release the hold when the repair passes.
5. [#1271](https://github.com/Langspan/LangSpan.dev/issues/1271) Check the final release tree including generated fixtures before it reaches users.
6. [#1196](https://github.com/Langspan/LangSpan.dev/issues/1196) Reconcile a crash after the ref moves so recovery records the landing exactly once.
7. [#1239](https://github.com/Langspan/LangSpan.dev/issues/1239) Refuse a selected failure even when the base also fails so a red base cannot admit more work.
8. [#1237](https://github.com/Langspan/LangSpan.dev/issues/1237) Expire quarantine at issue closure or day fourteen so a missing check cannot silently become permanent.
9. [#1249](https://github.com/Langspan/LangSpan.dev/issues/1249) Share the build budget and retain owned worktrees so concurrent proofs can finish.
10. [#1251](https://github.com/Langspan/LangSpan.dev/issues/1251) Keep per-test timings and accurate counts so the lead can distinguish a slow check from missing evidence.
11. [#1184](https://github.com/Langspan/LangSpan.dev/issues/1184) Verify the fast presubmit and the full promotion check together before relying on either.
12. [#1188](https://github.com/Langspan/LangSpan.dev/issues/1188) Overlap the full proof and required Linux check so an accepted candidate can merge when both pass.
13. [#1187](https://github.com/Langspan/LangSpan.dev/issues/1187) Run merge-back through the fast gate so a release leaves the integration branch ready.
14. [#1160](https://github.com/Langspan/LangSpan.dev/issues/1160) Check the delivery epic against its child receipts and timings once the release path works.
15. [#1194](https://github.com/Langspan/LangSpan.dev/issues/1194) Exercise the documented landing setup in a user's repository to expose any remaining private setup.
16. [#1218](https://github.com/Langspan/LangSpan.dev/issues/1218) Preserve the author's message when composing a promotion so references retain their meaning.
17. [#1240](https://github.com/Langspan/LangSpan.dev/issues/1240) Detect features that bypass trunk before the next release inherits unverified work.

### Tier 2. Finish the engineering foundation (20)

1. [#1297](https://github.com/Langspan/LangSpan.dev/issues/1297) Keep the migration owner moving one capability at a time while planted violations still fail after each move.
2. [#1161](https://github.com/Langspan/LangSpan.dev/issues/1161) Finish the restricted API migration at the qualification handoff and remove the last temporary permissions.
3. [#1169](https://github.com/Langspan/LangSpan.dev/issues/1169) Model the delivery and lease transitions that already needed human recovery and retain a failing configuration.
4. [#1159](https://github.com/Langspan/LangSpan.dev/issues/1159) Track each organic engineering criterion separately so completing the API migration cannot close the overhaul.
5. [#1168](https://github.com/Langspan/LangSpan.dev/issues/1168) Give the reviewer candidate-bound artifacts for visible behavior so review can catch a wrong result.
6. [#1195](https://github.com/Langspan/LangSpan.dev/issues/1195) Preserve all failures, counts and exit status when an agent shortens a check result.
7. [#1234](https://github.com/Langspan/LangSpan.dev/issues/1234) Reject a stale review artifact and use a seeded missed finding to check the reviewer.
8. [#1226](https://github.com/Langspan/LangSpan.dev/issues/1226) Check which shared-checkout operations preserve a peer's live edits before a worker uses them.
9. [#1212](https://github.com/Langspan/LangSpan.dev/issues/1212) Distinguish an observed Codex patch from an ambiguous shell event before assigning ownership.
10. [#1213](https://github.com/Langspan/LangSpan.dev/issues/1213) Distinguish a stopped turn from an ended session so recovery can find its owner.
11. [#1214](https://github.com/Langspan/LangSpan.dev/issues/1214) Show the actual read between refusal and retry to expose ineffective recovery advice.
12. [#1217](https://github.com/Langspan/LangSpan.dev/issues/1217) Distinguish trusted hooks, explicit admission and skipped guidance when explaining a refusal.
13. [#1209](https://github.com/Langspan/LangSpan.dev/issues/1209) Model expiry, crash and replay at the lease and spool boundaries where a retry can duplicate work.
14. [#1220](https://github.com/Langspan/LangSpan.dev/issues/1220) Give a refused worker a recovery it can perform with its existing grant.
15. [#1221](https://github.com/Langspan/LangSpan.dev/issues/1221) Require a capture of the specific hook event before advertising host behavior.
16. [#1222](https://github.com/Langspan/LangSpan.dev/issues/1222) Check compatibility notes against release fixtures to catch an undocumented store change.
17. [#1224](https://github.com/Langspan/LangSpan.dev/issues/1224) Keep source lookup and intent observation free of process launches behind a checked API.
18. [#1225](https://github.com/Langspan/LangSpan.dev/issues/1225) Check the published capabilities against valid and invalid protocol traces.
19. [#1230](https://github.com/Langspan/LangSpan.dev/issues/1230) Exercise shipped core operations through public clients to catch an inaccessible API.
20. [#1268](https://github.com/Langspan/LangSpan.dev/issues/1268) Check exit codes and installed skill guidance so the documented recovery is executable.

### Tier 3. Complete one supported swarm workflow (9)

1. [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152) Finish R5's labeled waits and R8's native agy acceptance on the candidate before exposing the picker. Defer R7 (Cursor) until another host solves a demonstrated workflow gap.
2. [#1153](https://github.com/Langspan/LangSpan.dev/issues/1153) Run one real task through protected checks, review, landing and the delivery report, with pause and resume. Do this before Cursor coverage.
3. [#1244](https://github.com/Langspan/LangSpan.dev/issues/1244) Exercise the production stage with a protected change, incomplete evidence and a required human review.
4. [#1197](https://github.com/Langspan/LangSpan.dev/issues/1197) Refuse a worker's completion after its claim lapses so the current owner can finish.
5. [#1242](https://github.com/Langspan/LangSpan.dev/issues/1242) Keep a declared intent from conferring task ownership or merge authority.
6. [#1243](https://github.com/Langspan/LangSpan.dev/issues/1243) Verify worker revocation during publication and replay before trusting recovered work.
7. [#1245](https://github.com/Langspan/LangSpan.dev/issues/1245) Enforce task prerequisites and worker slots across concurrent launches and recovery.
8. [#1215](https://github.com/Langspan/LangSpan.dev/issues/1215) Start from a released install in a clean local repository to check that the workflow is available without a service.
9. [#1267](https://github.com/Langspan/LangSpan.dev/issues/1267) Replace the hand-edited owner grant with an explicit terminal confirmation for the authorized action.

### Tier 4. Measure and improve (3)

1. [#1325](https://github.com/Langspan/LangSpan.dev/issues/1325) Run the authorized paired comparison on the frozen build to measure accepted work, intervention and cost.
2. [#1246](https://github.com/Langspan/LangSpan.dev/issues/1246) Use the matched outcomes to compare hand-started and swarm work. Identify uncovered criteria before proposing any additional trials.
3. [#1167](https://github.com/Langspan/LangSpan.dev/issues/1167) Attribute verification tokens where the run records support it and report the unknown share.

### Deferred. Does not advance the objective now (43)

1. [#1270](https://github.com/Langspan/LangSpan.dev/issues/1270) Revisit the required Linux time budget when the release ledger identifies it as the limiting step.
2. [#1252](https://github.com/Langspan/LangSpan.dev/issues/1252) Build shared Git histories when measured setup time justifies a new fixture.
3. [#1253](https://github.com/Langspan/LangSpan.dev/issues/1253) Reduce CLI launches when the timing ledger identifies a costly repeated path.
4. [#1254](https://github.com/Langspan/LangSpan.dev/issues/1254) Replace polling when index or check generation waits dominate the measured delay.
5. [#1255](https://github.com/Langspan/LangSpan.dev/issues/1255) Share large file fixtures once repeated construction limits delivery.
6. [#1256](https://github.com/Langspan/LangSpan.dev/issues/1256) Seed database images once timings justify the isolation work.
7. [#1257](https://github.com/Langspan/LangSpan.dev/issues/1257) Optimize property replay when its fixed-coverage cohort limits delivery.
8. [#1258](https://github.com/Langspan/LangSpan.dev/issues/1258) Share fake host setup when installer fixtures dominate a measured run.
9. [#1259](https://github.com/Langspan/LangSpan.dev/issues/1259) Reduce coordinator boots when repeated scenario setup becomes the measured bottleneck.
10. [#1260](https://github.com/Langspan/LangSpan.dev/issues/1260) Synchronize transports when measured readiness waits delay a required check.
11. [#1261](https://github.com/Langspan/LangSpan.dev/issues/1261) Advance test clocks explicitly when observation sleeps dominate the suite.
12. [#1262](https://github.com/Langspan/LangSpan.dev/issues/1262) Drive timeout and expiry deadlines directly when the ledger identifies those tests.
13. [#1263](https://github.com/Langspan/LangSpan.dev/issues/1263) Replace contention setup sleeps with rendezvous when that cohort limits the gate.
14. [#1264](https://github.com/Langspan/LangSpan.dev/issues/1264) Remove nested harness setup when its repeated work dominates a measured run.
15. [#1265](https://github.com/Langspan/LangSpan.dev/issues/1265) Optimize core lookup and eviction after a representative run shows the cost.
16. [#1266](https://github.com/Langspan/LangSpan.dev/issues/1266) Apply proven fixtures to the medium-duration tests after the slower cohorts justify them.
17. [#1272](https://github.com/Langspan/LangSpan.dev/issues/1272) Qualify a twelve-agent delivery run after one smaller crew repeatedly delivers accepted changes.
18. [#1191](https://github.com/Langspan/LangSpan.dev/issues/1191) Revisit the sub-minute suite target when the delivery record shows suite time limits accepted throughput.
19. [#1181](https://github.com/Langspan/LangSpan.dev/issues/1181) Build fewer test binaries when build time limits the working gate.
20. [#1182](https://github.com/Langspan/LangSpan.dev/issues/1182) Rebalance shards when measured imbalance limits the required run.
21. [#1183](https://github.com/Langspan/LangSpan.dev/issues/1183) Narrow fast checks after the runtime reader checks cover missed dependencies.
22. [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162) Remove comments alongside each component correction. A repository-wide sweep adds no ownership boundary.
23. [#1186](https://github.com/Langspan/LangSpan.dev/issues/1186) Split the library only if measured rebuild time justifies a new crate boundary.
24. [#1165](https://github.com/Langspan/LangSpan.dev/issues/1165) Broaden generated UI tests when a recurring interface defect warrants the investment.
25. [#1170](https://github.com/Langspan/LangSpan.dev/issues/1170) Test the combined-invariant hypothesis when a real collision supplies an independent oracle.
26. [#1163](https://github.com/Langspan/LangSpan.dev/issues/1163) Add a state-chart review skill after recordings expose a repeated review miss.
27. [#1164](https://github.com/Langspan/LangSpan.dev/issues/1164) Automate post-release user runs once the underlying manual loop has a measured yield.
28. [#1198](https://github.com/Langspan/LangSpan.dev/issues/1198) Score review variants after the campaign has comparable missed and retained findings.
29. [#1200](https://github.com/Langspan/LangSpan.dev/issues/1200) Investigate tool-list byte stability when cache churn affects the supported workflow.
30. [#1201](https://github.com/Langspan/LangSpan.dev/issues/1201) Add Grok Build when a working crew needs another host.
31. [#1207](https://github.com/Langspan/LangSpan.dev/issues/1207) Restrict the lead's toolset per harness when ownership failures show the existing controls are insufficient.
32. [#1210](https://github.com/Langspan/LangSpan.dev/issues/1210) Run a separate briefing-cache experiment when the fresh comparison identifies a cost worth isolating.
33. [#1211](https://github.com/Langspan/LangSpan.dev/issues/1211) Broaden dashboard parity checks when recovery through that surface becomes essential.
34. [#1216](https://github.com/Langspan/LangSpan.dev/issues/1216) Add a Collisions view receipt when the crew needs that surface to recover a refused write.
35. [#1219](https://github.com/Langspan/LangSpan.dev/issues/1219) Replay recipient and grant failures when cross-session messaging limits the demonstrated workflow.
36. [#1223](https://github.com/Langspan/LangSpan.dev/issues/1223) Expand startup naming checks when a setup failure shows naming blocks a new user.
37. [#1227](https://github.com/Langspan/LangSpan.dev/issues/1227) Distinguish host send from model-visible receipt when the workflow depends on that transport.
38. [#1228](https://github.com/Langspan/LangSpan.dev/issues/1228) Confine and verify Hermes lookups before choosing Hermes for an active workflow.
39. [#1229](https://github.com/Langspan/LangSpan.dev/issues/1229) Expand installer inventory checks when additional host scopes enter the campaign.
40. [#1232](https://github.com/Langspan/LangSpan.dev/issues/1232) Extend the comment-substitution check when component work exposes an escape from the existing ratchet.
41. [#1233](https://github.com/Langspan/LangSpan.dev/issues/1233) Check ADR supersession metadata when stale links impede an active engineering decision.
42. [#1166](https://github.com/Langspan/LangSpan.dev/issues/1166) Choose a Lean proof when a concrete algorithm and failure justify it.
43. [#1193](https://github.com/Langspan/LangSpan.dev/issues/1193) Retain the 4 December release ranking as history. The owner's 6 December campaign supplies the current order.
