# ADR 0065: Deliver each change through a bounded trunk gate and verified promotion

**Status:** Accepted design for this repository, 4 December 2026. Authority is the owner's P0 direction to use the engineering knowledge and skills, make delivery 100× faster, cap the warm trunk gate at 60 seconds and judge the result by progress through the backlog. Implementation and timing evidence are tracked in [epic #1160](https://github.com/Langspan/LangSpan.dev/issues/1160).

## Context

The median commit waited 2.1 hours to reach trunk. Two of 65 commits reached main in the measurement window. Their green promotion waited 5 hours 55 minutes for a person. Even with that wait removed, the full local gate took 17.4 minutes and the required Linux check took 15.5 minutes. In a later run, a single passing test took 134.594 seconds. These measurements make three changes necessary. Start ready work, bound the check inside the push turn and shorten the slowest remaining verification lane. (ORG-015, EXE-001, PAR-002, SRC-031.) [Baseline](../plans/fast-landing-gate.md) · [Full-suite investigation](https://github.com/Langspan/LangSpan.dev/issues/1191)

## Decision

Use one shared edit checkout and a bounded machine build budget. Queue each accepted change immediately, oldest eligible first. One holder checks a bounded batch on a clean combined tree and may publish only that exact tree, by fast-forward. Run the base's Tier 1 policy within a hard 60 s limit. Wider evidence that exceeds the budget must finish outside the turn and match again at publication. Record it in end-to-end time. (SYS-001, SYS-002, SYS-003, REV-005, PAR-005.)

Start a full run for **each** trunk push and require full proof before main. A newer push cannot cancel, absorb or certify an earlier push. Include documentation, release syncs and tree-identical pushes. Preserve the full workload and compare counts per shard and logical identities before and after moving checks. A red trunk stops ordinary work. Park waiters. The owner directs a repair or revert through the turn, then closes the hold after full proof on the repaired tree. A red issue must also hold already-armed auto-merges (#1269). (EXE-007, VER-007, VER-011, REV-005.)

Overlap full verification with GitHub on an immutable snapshot. Require a successful full result on the exact merge tree and every protected check, including Linux, Workflows and Content. Bind the actual merge to the validated base and head. Merge promotions with a merge commit here. Apply the same evidence rule to the final release PR after its fixtures arrive. The release app builds and verifies the tagged and published artifacts. No path authorizes a forced push. (REV-005, SRC-026, ORG-016.) [Decision on Linux](https://github.com/Langspan/LangSpan.dev/issues/1188) · [Decision on merge commits](https://github.com/Langspan/LangSpan.dev/issues/1248)

## Earlier clauses superseded in this repository

The scope in each row matters for other repositories that use LangSpan. The linked records retain the original decisions and rationale.

| Record and clause | Decision here and reason |
| --- | --- |
| [0007](0007-check-evidence-integration-and-landing.md), “Combining without a checkout” and “What is touched” require a fresh temporary worktree removed after each check | Reuse a clean, verifier-owned path under exclusive ownership. Verify its contents before and after. The baseline lost incremental builds when paths changed (#1181). REV-005, EXE-006 |
| 0007, “The landing queue” limits the line to eight and empties it on coordinator restart | Bound the active batch at eight. Preserve ordered, visible overflow and unfinished submissions across restart. Turns still expire and restart ends their authority. At ten or more producers, unranked retry loses fairness (#1241, #1249). SYS-001, SYS-002 |
| [0024](0024-write-check-and-landing-depth-beyond-the-launch-bar.md), F8 waits for every reported head check | Use an immutable checked merge candidate, full evidence and the repository's required checks. Keep optional platform signals running at their triggers. Windows took 30.4 min on #1149. Linux found two macOS escapes. PAR-002, VER-007 |
| [0046](0046-shared-checkout-by-default.md), “Landing is one step” gives a redirected default-branch rebase/push recipe | Route a producer to the configured trunk lander. Only a verified promotion or release PR updates main. A feature cannot reach main on Tier 1 evidence (#1235, #1240). Keep the shared-checkout default and owned commits. REV-005, PAR-006 |
| [0054](0054-landing-gate-declared-in-the-repository.md), “Strict” and full PR parity before push, including reruns | Enforce base-owned Tier 1 at trunk and full evidence before main. An inherited selected failure blocks, except the owner's narrow D5 quarantine. Compare with base for diagnosis. Record the first failure, preserve test counts and apply D2 to advisories/policy. Full-suite duration exceeds the turn budget (#1180, #1183, #1184). EXE-007, VER-007 |
| 0054, the gate command comes from the base but its script can come from the candidate | Pin the executable policy, selector, quarantine and delegated verifier to the fetched base. Run them against candidate contents. A change can otherwise alter its own acceptance at the same path (#1238). VER-011 |
| 0054, “The real error first” replaces the workspace's last log | Keep an immutable per-attempt log and a latest-run alias. The overwritten failure on 4 December could no longer be diagnosed (#1250). ORG-007, EXE-012 |
| 0054, “Promotion” accepts skipped/neutral results and squashes on a matching head. The after-landing path waits for issue closing | Start verification and snapshot preparation on push. Require complete full evidence, positive required results and an atomic base/head check. Use merge commits to retain ancestry and avoid repeated sync conflicts. Separate issue-closing retries from publication (#1179, #1235, #1248). SYS-003, REV-005 |
| 0054, “Stop the line” reads promotion health before taking the turn and reopens on a promotion verdict | Consume full-trunk failures even before a promotion exists. Recheck at publication. Reopen on an exact full repair verdict that accounts for outstanding failures. A stale green or a fix trailer cannot release the queue (#1184). SYS-003, VER-006 |
| 0054, “Snapshots and release titles” repeats a full gate under the turn on a changed merge-back | Check the merge tree in Tier 1, then run full verification for that push. The release sync held the turn for 10.7 min (#1187). REV-005, PAR-002 |
| [0058](0058-a-release-pull-request-carries-its-fixtures.md), “The Linux check is the gate” on a release PR | Also require full proof on the final merge tree containing the version and fixtures. The fixtures push changes the candidate and restarts checks. Keep the real Linux requirement and post-tag verification (#1271). REV-005, VER-011 |
| [0060](0060-land-throughput-under-a-fat-gate.md), maximize landings per turn, remote-tip handoff to a land session, long waits for a fat gate | A shared producer submits owned commits accessible to the lander immediately. Fetchable refs still serve separate clones. Batch only ready tickets. Use a durable receipt instead of tying delivery to a lead or a waiting process. A 47-commit single submission hid the unit of bisection. Preserve one turn, bounded batching, bisection and prompt promotion (#1241). SYS-001, PAR-002, PAR-004 |
| [0061](0061-land-gate-matches-ci-full-lane.md), build once and run six local shards plus all PR checks before push, forbid the fast lane, target 1–2 min | Move the full build, shards and cross-cutting checks to every trunk push and require full results before main. Tier 1 has base-owned scope and a 60 s ceiling. Keep build-once sharding where measured and existing benchmark triggers. Missing full-only failures in November justify an enforced second lane (#1184, #1251). VER-007, EXE-007 |

The older fast-gate plan's “newest tip covers every landing” and “restart from newest” are superseded as well. They leave intermediate *pushed trees* untested. Batch *before* publication to amortize full runs. Keep durable work for every published ref update. D4's proposal to move required Linux after merge remains observe-only. (REV-005, SYS-001, VER-007.)

## Decisions retained

Keep ADR 0007's tree binding, bounded turn renewal, non-forced push and moved-base retries. Keep ADR 0026's owned-hunk commit, ADR 0030's after-edit feedback and ADR 0046's shared workspace and explicit isolation exceptions. ADR 0031's SemVer, native archives, draft, provenance, installation check and withdrawal address properties a source test cannot check. Keep ADR 0055's Windows lane and ADR 0058's fixtures before merge, bounded release-app authority and tag recheck. ADRs 0047, 0059 and 0063 govern choosing and dispatching agent work. The landing queue orders submitted work only. The parallel 4 December shared-checkout work already records the merge choice in 0054. This status amendment also covers the older branch text. (REV-005, EXE-007, ORG-016, PAR-003.)

## Promotion cutover

The client reads the red report and the full push run, disables outstanding
auto-merge requests, and requires local full proof for the snapshot and its
current base. Its follower retries held work. The owner directs the repair
and closes the report after the repaired run passes.

The enrolled client currently holds even a green final merge. Cutover needs
a merge authority that orders a red transition
against a merge already in flight. The acceptance drill opens the red report
after the last client read, moves each parent in turn, and observes the
server’s refusal. Run the repair and verify that the follower delivers it to
main. Once that mechanism is in service it owns the hold and its release.
The owner no longer monitors promotion or cancels auto-merge by hand.

## Consequences and revisit

An unselected failure can briefly reach trunk. A stopped line, a selection escape and a failed release installation each produce a receipt, a repair owner and a regression case. Main must wait if a required runner, reproducible full result or safe atomic merge is unavailable. At twelve agents we may need more verifier service capacity or smaller fixture costs. Apply admission backpressure until the backlog drains. (SYS-001, EXE-012, ORG-015.)

Review this decision against accepted backlog issues per hour, p50 and tail time, first-attempt failures, escapes, cost per accepted change and actual verified releases. Revisit any budget after comparable runs show the floor. A change to required checks or branch protection needs owner review. The targets are 75 s from commit to trunk, 240 s to main and seconds for an eligible docs-only landing. [Stage budgets, proof obligations and work packages](../plans/delivery-pipeline.md)
