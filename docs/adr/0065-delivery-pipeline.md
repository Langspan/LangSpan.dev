# ADR 0065: Deliver each change through a bounded trunk gate and verified promotion

**Status:** Accepted design for this repository, 4 December 2026. Authority is the owner's P0 direction to use the engineering knowledge and skills, make delivery 100× faster, cap the warm trunk gate at 60 seconds and judge the result by progress through the backlog. Implementation and timing evidence are tracked in [epic #1160](https://github.com/Langspan/LangSpan.dev/issues/1160). Amended on 11 December 2026 to a single integration branch, `main` (see [the amendment](#amendment-one-branch-11-december-2026)).

## Amendment: one branch, 11 December 2026

The owner chose on 11 December 2026 to make `main` the only integration branch ([plan](../plans/2026-12-11-0608-chore-high-trust-delivery-freeze-and-prune-plan.md)). Since 6 December every red `main` had come from the two-branch flow's meta-checks (reconcile polling, superseded runs), none from a broken binary. This amends the decision below:

- `langspan land` lands onto `main` (`.langspan/land.json`) through the same base-owned Tier 1 gate and its 60 s limit. Nothing is promoted or merged back.
- Each push to `main` runs the full Linux lane, and pushes share one concurrency group, so only the newest waits. macOS runs after merge in `macos-postmerge.yml`, once per burst of landings. Windows runs on each push.
- A red Linux or macOS check opens a `main-red` issue for that platform (`scripts/ci-main-red.py`), which closes when the platform is green again. While one is open, `langspan land` takes only an exact revert carrying `Fixes-main-red: #N`. This replaces the `trunk-red` hold and `trunk-red-close.yml`.
- "Full proof before main" becomes full proof before publication: `@next` and `@latest` publish only a commit with green Rust checks, Windows and macOS post-merge runs (`scripts/green-sha.sh`), and `@latest` reads the release commit's first parent.
- The dequeue watcher (`watch-merge-queue.py`, `queue-receipts.py`, `trunk-hold-watch.yml`) is deleted. Once the owner removed `Trunk hold` from the `main` ruleset, `scripts/trunk-hold.py`, its `check.yml` job and `pr-wip-limit.yml` were deleted too. The landing queue, which takes one landing at a time, replaces the pull request work-in-progress limit.
- Pull requests to `main`, such as release pull requests, still pass the merge queue with the Linux, Workflows and Content checks.

Where the text below says trunk, read the integration branch. The "Promotion cutover" section records the two-branch design this replaces.

## Amendment: no merge queue, 22 December 2026

The owner retired GitHub's merge queue. A pull request is squash-merged directly into `main` once its checks pass ([process](../development-process.md#integration)). This replaces the last point above and the merge queue described below. On 23 December 2026 the queue was removed from `.github/desired-settings.json`, with the ruleset proposal, the workflows' `merge_group` triggers and the gate code that read a merge group. Turning a queue on again needs those first, or its required checks never report.

## Amendment: promotion removed, 23 December 2026

LangSpan's `promote` command, its follower and its hold on landings were removed ([ADR 0054](0054-landing-gate-declared-in-the-repository.md#promotion-removed-23-december-2026)). Every rule below about promoting, snapshots, the follower or its hold is a record. The bounded gate, the push turn and full proof before publication stand.

## Amendment: one release channel, 23 December 2026

The `@next` pre-releases and the daily `@latest` train that promoted them were removed. A release is the merged release pull request: its first parent must be green on Linux, Windows and macOS, and its own archives must pass the smoke tests that `@next` ran before. A change of hosted policy since the last release still waits for the owner, as it did for `@next` and for each `@latest` the train promoted; it now also waits when a person merges the release pull request. The check of the published npm package and its kill switch moved into `release.yml` too. Where this record says `@next`, it describes the earlier design.

## Context

On 3–4 December 2026, 65 commits reached trunk in three landings across several builds. The median time from commit authoring to trunk was 2.1 hours. Only two commits reached main by the cutoff. Their promotion (#1149) waited 5 hours 55 minutes after its last green check for a person to merge it. The required Linux check on that PR took 15.5 minutes. One full local gate on the 47-commit B4 landing took 17.4 minutes. [Landing and promotion records](../plans/fast-landing-gate.md#2-baseline).

On 4 December 2026, six local nextest shards completed 3,600 cases on a 12-core Apple M6 with 16 GB of memory. The longest passing case took 134.594 seconds on LangSpan 0.49.1 (`cdd7d811`, test profile). [Test capture](../plans/delivery-pipeline.md#what-the-clock-measures).

Start ready work, bound the check inside the push turn and shorten the slowest remaining verification lane. (ORG-015, EXE-001, PAR-002, SRC-031.)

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
| [0024](0024-write-check-and-landing-depth-beyond-the-launch-bar.md), F8 waits for every reported head check | Use an immutable checked merge candidate, full evidence and the repository's required checks. Keep optional platform signals running at their triggers. On 4 December 2026 the Windows check on promotion #1149 took 30.4 min. The [Linux decision](https://github.com/Langspan/LangSpan.dev/issues/1188) cites two merge-group commits that passed on macOS and failed on Linux. PAR-002, VER-007 |
| [0046](0046-shared-checkout-by-default.md), “Landing is one step” gives a redirected default-branch rebase/push recipe | Route a producer to the configured trunk lander. Only a verified promotion or release PR updates main. A feature cannot reach main on Tier 1 evidence (#1235, #1240). Keep the shared-checkout default and owned commits. REV-005, PAR-006 |
| [0054](0054-landing-gate-declared-in-the-repository.md), “Strict” and full PR parity before push, including reruns | Enforce base-owned Tier 1 at trunk and full evidence before main. An inherited selected failure blocks, except the owner's narrow D5 quarantine. Compare with base for diagnosis. Record the first failure, preserve test counts and apply D2 to advisories/policy. Full-suite duration exceeds the turn budget (#1180, #1183, #1184). EXE-007, VER-007 |
| 0054, the gate command comes from the base but its script can come from the candidate | Pin the executable policy, selector, quarantine and delegated verifier to the fetched base. Run them against candidate contents. A change can otherwise alter its own acceptance at the same path (#1238). VER-011 |
| 0054, “The real error first” replaces the workspace's last log | Keep an immutable per-attempt log and a latest-run alias. The overwritten failure on 4 December could no longer be diagnosed (#1250). ORG-007, EXE-012 |
| 0054, “Promotion” accepts skipped/neutral results and squashes on a matching head. The after-landing path waits for issue closing | Start verification and snapshot preparation on push. Require complete full evidence, positive required results and an atomic base/head check. Use merge commits to retain ancestry and avoid repeated sync conflicts. Separate issue-closing retries from publication (#1179, #1235, #1248). SYS-003, REV-005 |
| 0054, “Stop the line” reads promotion health before taking the turn and reopens on a promotion verdict | Consume full-trunk failures even before a promotion exists. Recheck at publication. Reopen on an exact full repair verdict that accounts for outstanding failures. A stale green or a fix trailer cannot release the queue (#1184). SYS-003, VER-006 |
| 0054, “Snapshots and release titles” repeats a full gate under the turn on a changed merge-back | Check the merge tree in Tier 1, then run full verification for that push. On 4 December 2026 the 0.49.1 release sync held the turn for 10.7 min during one full local gate (#1187). REV-005, PAR-002 |
| [0058](0058-a-release-pull-request-carries-its-fixtures.md), “The Linux check is the gate” on a release PR | Also require full proof on the final merge tree containing the version and fixtures. The fixtures push changes the candidate and restarts checks. Keep the real Linux requirement and post-tag verification (#1271). REV-005, VER-011 |
| [0060](0060-land-throughput-under-a-fat-gate.md), maximize landings per turn, remote-tip handoff to a land session, long waits for a fat gate | A shared producer submits owned commits accessible to the lander immediately. Fetchable refs still serve separate clones. Batch only ready tickets. Use a durable receipt instead of tying delivery to a lead or a waiting process. A 47-commit single submission hid the unit of bisection. Preserve one turn, bounded batching, bisection and prompt promotion (#1241). SYS-001, PAR-002, PAR-004 |
| [0061](0061-land-gate-matches-ci-full-lane.md), build once and run six local shards plus all PR checks before push, forbid the fast lane, target 1–2 min | Move the full build, shards and cross-cutting checks to every trunk push and require full results before main. Tier 1 has base-owned scope and a 60 s ceiling. Keep build-once sharding where measured and existing benchmark triggers. Missing full-only failures in November justify an enforced second lane (#1184, #1251). VER-007, EXE-007 |

The older fast-gate plan's “newest tip covers every landing” and “restart from newest” are superseded as well. They leave intermediate *pushed trees* untested. Batch *before* publication to amortize full runs. Keep durable work for every published ref update. D4's proposal to move required Linux after merge remains observe-only. (REV-005, SYS-001, VER-007.)

## Decisions retained

Keep ADR 0007's tree binding, bounded turn renewal, non-forced push and moved-base retries. Keep ADR 0026's owned-hunk commit, ADR 0030's after-edit feedback and ADR 0046's shared workspace and explicit isolation exceptions. ADR 0031's SemVer, native archives, draft, provenance, installation check and withdrawal address properties a source test cannot check. Keep ADR 0055's Windows lane and ADR 0058's fixtures before merge, bounded release-app authority and tag recheck. ADRs 0047, 0059 and 0063 govern choosing and dispatching agent work. The landing queue orders submitted work only. The parallel 4 December shared-checkout work already records the merge choice in 0054. This status amendment also covers the older branch text. (REV-005, EXE-007, ORG-016, PAR-003.)

## A gate that ran no check

The owner decided on 10 December 2026 ([#1361](https://github.com/Langspan/LangSpan.dev/issues/1361)) how the merge-back gate's record counts as evidence. A record binds a verdict to a tree. `promote` reuses a passed or failed record for the same tree, gate and policy (#1178), so an unchanged tree is not retried until it passes by chance. A gate that fails before any check runs says nothing about the tree. Such a run is recorded as inconclusive and not reused:

- a gate that reports its steps as `land-gate:` lines exits non-zero before any line that starts a step. A step line starts with a UTC time or ends with its limit, as `scripts/land-gate.sh` and `scripts/land-tier1.py` print them. A unit test reads both scripts and fails when those lines change;
- a gate that prints no `land-gate:` lines exits 127 or 126, the shell's codes for a command it could not find or run.

The first rule covers the case that started it: `promote` ran without `cargo` on `PATH`, and `land-tier1.py` stopped while choosing its steps. Once a step line appears, a failure is a verdict whatever its exit code, so a step that runs a missing binary is reused. A gate that prints no `land-gate:` lines and fails with another code keeps the old rule, so its failure is reused. A gate that cannot be started at all returns an error and records nothing. `promote` reports such a run as `not_now`. It says the gate could not start, names the missing tool when the output does, and says a retry runs the gate again. A failure after a step started is still reused, even when a tool was missing inside that step. A pre-step failure caused by the tree, such as an unreadable `Cargo.toml`, runs again on each retry. It still never counts as a pass. Tier 1 `langspan land` reuses only a passing record, so its records were not affected. (REV-005, VER-011.)

## Promotion cutover

Superseded on 11 December 2026 by [the single-branch amendment](#amendment-one-branch-11-december-2026); kept as the record of the two-branch design.

On 4 December 2026 the owner chose GitHub’s merge queue for main, with merge
commits and the existing Linux, Workflows and Content requirements. A group
requests checks on its synthetic head, which includes the target and work
ahead of the PR. A change to that group can require a new build. GitHub
documents check submission and queue removal as separate operations. It
offers no atomic callback from the final ref update to our trunk verifier.
[Managing a merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue) · [Merge group event](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#merge_group)

| Mechanism | Authority and detection-to-enforcement interval |
| --- | --- |
| Required group check and dequeue watcher (proposed) | A passing check records the trunk observation at that time. GitHub accepts a removal request for a PR node. For each affected entry, record detection, the dequeue reply and confirmation that the PR is open or closed outside the queue. Record an earlier merge with its OID. The interval includes event delivery, runner wait, queue enumeration, mutation and readback. GitHub publishes no maximum. [Queue mutations and inputs](https://docs.github.com/en/graphql/reference/pulls#dequeuepullrequest) |
| Required check read again at merge | Rules require checks from the configured source on the candidate. A previously reported success contains no live reference to a trunk issue. GitHub documents neither a synchronous external recheck at the ref update nor a latency guarantee for replacing an earlier success. There is no established enforcement interval for a later red using this check alone. [Required status checks](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks) |
| Watcher activates a restrict-updates ruleset | Only bypass actors may update the protected ref once this rule takes effect. Updating it needs repository administration write permission on a GitHub App installation token or fine-grained personal access token. The ordinary workflow token lacks this permission. The interval includes detection, runner wait, API update and GitHub’s enforcement. An API acknowledgement has no documented propagation deadline or ordering against a locked merge. This alternative also needs safe restoration of concurrent administrative changes. [Restrict updates](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets#restrict-updates) · [Ruleset permissions](https://docs.github.com/en/rest/repos/rules#update-a-repository-ruleset) |

**Pending owner decision.** Accept a per-entry hold when GitHub confirms
removal, with reconciliation of merges that win before confirmation. A red
report starts revocation. An observed empty queue is a snapshot. Subsequent
entries need their own admission and group check. A watcher failure leaves
the outcome unresolved. The five-minute schedule supplements issue events
and completed trunk runs. Actions can delay or drop scheduled runs. An issue
created by a workflow token may produce no issue-triggered run.
[Schedule delivery](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule) · [Workflow token events](https://docs.github.com/en/actions/concepts/security/github_token)

The proposal retains all three check contexts and adds the Actions-issued
`Trunk hold`. It requests one build and one merge at a time, `ALLGREEN`,
a minimum group size of one, zero accumulation wait, merge commits and a
60-minute CI response timeout. The timeout ejects a candidate missing its
checks. It puts no bound on revocation. The proposal removes the live
repository-role PR bypass so that the same requirements govern each PR.
Review changes to the workflow that supplies a required context as part of
the trusted policy. The ruleset proposal was `.github/main-merge-queue.proposed.json`.

On a promotion PR the check validates its immutable push evidence. In the
group it verifies every declared hosted job on that group SHA and the first
full push run on the current trunk SHA. Markdown-only groups run the full
lane. A promotion also needs its locally verified snapshot tree to match the
group tree and include the base. An open red report, an incomplete inventory
or unreadable evidence stops the check. Enqueue pins the PR head with
`expectedHeadOid`. The follower reads membership on every restart and
resumes the same eligible promotion after authorized repair, full evidence
and report closure. A failed snapshot can require a verified replacement.
[Enqueue without auto-merge](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/merging-a-pull-request-with-a-merge-queue)

Production stays held until the lead qualifies the ordering on GitHub, the
owner accepts the interval, and the lead activates both the rules and the
branch variable. The fake exercises both orders. Its elapsed times do not
measure GitHub. [Scratch qualification and activation](../plans/merge-queue-qualification.md)

## Consequences and revisit

An unselected failure can briefly reach trunk. A stopped line, a selection escape and a failed release installation each produce a receipt, a repair owner and a regression case. Main must wait if a required runner, reproducible full result or safe atomic merge is unavailable. At twelve agents we may need more verifier service capacity or smaller fixture costs. Apply admission backpressure until the backlog drains. (SYS-001, EXE-012, ORG-015.)

Review this decision against accepted backlog issues per hour, p50 and tail time, first-attempt failures, escapes, cost per accepted change and actual verified releases. Revisit any budget after comparable runs show the floor. A change to required checks or branch protection needs owner review. The targets are 75 s from commit to trunk, 240 s to main and seconds for an eligible docs-only landing. [Stage budgets, proof obligations and work packages](../plans/delivery-pipeline.md)
