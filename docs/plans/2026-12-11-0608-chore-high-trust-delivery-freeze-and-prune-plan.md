---
title: Single-Branch Main Cutover and Delivery Pruning - Plan
type: chore
date: 2026-12-11
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# Single-branch main cutover and delivery pruning: plan

## Goal capsule

- **Objective:** Make `main` the only integration branch in one bounded pass, then return agent capacity to LangSpan product features. Commits land on `main` through `langspan land` (the Tier 1 local gate). `@next` is cut from a `main` SHA that is green on Linux, Windows and macOS. `@latest` is released by release-please on `main`. There is no `trunk`, no promotion pull request and no merge-back.
- **Means:** ship 0.57.2 on today's flow (U1), retarget CI and landing to `main` and promote that change one last time (U2), delete `scripts/trunk-hold.py` and its required check (U3), then the owner deletes `trunk` (U4). There is no freeze and no hold on product work during or after the pass.
- **Authority:** owner decisions of 11 Dec (this revision) > `.context-audit/state.json` (`owner_approvals`, `flow_policy`) > the owner's 11 Dec playbook text. Repository facts override the playbook wherever they disagree (see "Repo facts that contradict the playbook").
- **Execution profile:** U1 and U4 are operations. U2 and U3 are one landing each. The pass needs four owner actions, listed as exact commands in "Owner actions". Ruleset, environment and branch changes are owner-only.
- **Stop conditions:**
  - `main` goes red after U2 or U3 and an exact revert does not turn it green: stop landings and repair.
  - An `@next` or `@latest` cut refuses for a reason other than the expected hosted_policy review: stop and roll back the last unit.
  - A unit needs a ruleset or environment change not listed in "Owner actions": stop and ask the owner.
- **Who finishes:** the owner runs the owner actions and the U2 promotion. The lead runs U1 and the verification steps. A worker implements U2 and U3. Python ports (Batch 2, 3 and 4) stay parked.

---

## Product contract

### Summary

Collapse the two-branch flow to single-branch `main` (Option B) and prune the machinery that only the two-branch flow needed:

- `langspan land` targets `main`: `.langspan/land.json` `"onto"` becomes `main`
- merge-queue reconcile goes (`scripts/watch-merge-queue.py`, `scripts/queue-receipts.py`, `.github/workflows/trunk-hold-watch.yml`)
- `scripts/trunk-hold.py`, the required `Trunk hold` check and `pr-wip-limit.yml` go
- macOS keeps running after merge, coalesced, on `main`; `@next` and `@latest` publish only a SHA green on all three platforms
- `@next` computes its version npm-first: `max(npm @latest, Cargo.toml)` plus one patch

### Problem frame

Since 6 December, every red `main` badge came from meta-checks: reconcile polling, superseded runs and solo-owner test integrity. None came from a broken `langspan` binary. The two-branch flow is the source of that work: promotion pull requests, merge-back after each release, a version inversion between trunk's `Cargo.toml` and npm `@latest`, and a reconcile watcher that dequeues `main` when trunk's tip has no green run. A single branch removes promotion, merge-back and reconcile together.

### Requirements

- R1. 0.57.2 is published as `@latest` through the existing release-please flow as soon as `main` is green (U1).
- R2. After U2, `langspan land` pushes to `main`. No workflow, script or hook reads `trunk` as the integration branch.
- R3. `@next` publishes only a `main` SHA with green Rust checks (Linux), Windows and macOS post-merge runs. Its core version is the patch after the higher of npm `@latest` and that SHA's `Cargo.toml`. If npm cannot be read, or `latest` is not `X.Y.Z`, the cut refuses.
- R4. `@latest` publishes only when the release commit's parent is green on Linux, Windows and macOS. Otherwise the draft Release stays a draft and nothing reaches npm.
- R5. macOS runs once per burst of landings on `main`, not once per push.
- R6. A red `main` stops landings until an exact revert or a repair turns it green, as a red trunk does today.
- R7. Reconcile, `trunk-hold.py` and the `Trunk hold` check are gone, and no required check depends on them.
- R8. `main` keeps its ruleset throughout the pass, and every unit has a rollback.

### Key decisions

- **Option B over Option A (owner, 11 Dec).** This overrides the earlier choice of a pruned two-branch flow. The playbook rated Option B a medium-to-high rewrite. The repository check below shows it is mostly workflow and script retargeting: the landing code in `src/checks/landing/` is branch-generic and reads `"onto"`.
- **No freeze (owner, 11 Dec).** Product work continues throughout. The pass is bounded by its four units, not by a calendar window.
- **Keep `langspan promote` in the product.** This repository stops using it, but it is an adopter feature for two-branch teams. Removing it is a separate product decision (OQ2).

### Success criteria

- After U3, a product commit goes from `langspan land` to `@next` with no owner touch and no merge-back, unless it changes a hosted_policy path.
- The first `@latest` after the pass needs no merge-back, and its release gate reads the macOS run of `main`.
- No required check on `main` can go red from queue bookkeeping.

### Scope boundaries

- Not porting any Python (Batch 2, 3 and 4 stay parked). U2 and U3 edit Python files only to retarget or delete them.
- Not building an automatic revert bot. Today's stop-the-line rule (landings refused while the red issue is open, except exact reverts) moves to `main` unchanged.
- Not adding a separate last-known-good pointer. The newest `@next` tag is that pointer: `next.yml` already picks the newest SHA green on all three platforms.
- Not touching npm Trusted Publisher settings, OIDC bindings or environment protection rules from agent lanes.

### Open questions

- OQ1 (U4): How long does `trunk` stay after U2 as a rollback target? Recommendation: until one `@next` and one `@latest` have published from `main`, at most seven days.
- OQ2 (after the pass): Does `langspan promote` stay a supported product command for adopters, or is it removed with its tests? This pass keeps it.
- OQ3 (U1): The lead's token cannot list organization secrets (HTTP 403). Is there an organization-level `NPM_TOKEN`?
- OQ4 (U2): Is every account that runs `langspan land` a repository admin, so its push to `main` goes through the `main` ruleset's bypass (admin role, mode `always`)? U2 checks it before the promotion.

---

## Planning contract

### Repo facts that contradict the playbook

Checked against `origin/trunk` 7822fc3a, `origin/main` c34c9f08, GitHub and npm on 11 Dec.

- **`trunk` is already contained in `main`.** `main` is trunk plus the #1443 merge commit, with equal trees. After 0.57.2 merges, one last merge-back puts its version bump on `trunk`, and the U2 promotion is then the final trunk-to-main move.
- **The landing code is branch-generic.** `src/checks/landing/gate.rs` reads `"onto"` from `.langspan/land.json`, and its tests already parse `"onto": "main"`. The hard-coded `trunk` lives in scripts, workflows and one hook: `scripts/land-gate.sh`, `scripts/land-tier1.py`, `scripts/land-precheck.py`, `scripts/check.sh`, `.claude/hooks/issue-close.py` and 12 workflows (2 more mention it only in comments). Product code mentions `trunk` only in test fixtures and in `langspan setup`'s branch detection, which stay.
- **No auto-revert exists.** The repair path is stop-the-line: `scripts/land-tier1.py` refuses a landing while a `trunk-red` issue is open, unless each commit is an exact `git revert` carrying `Fixes-trunk-red: #N`. Separately, `check.yml`'s `main-red` job (`scripts/ci-main-red.py`) files non-blocking per-platform issues on `main` pushes and reruns infrastructure failures through `rerun-failed.yml`.
- **A push to `main` runs full macOS in `check.yml` today.** Only trunk pushes skip it in favor of `macos-postmerge.yml`. Without retargeting, every landing on `main` would cost a full macOS run.
- **`@next` already proves macOS on its own.** `next.yml` gate 2 picks the newest commit with green Rust checks, Windows and `macos-postmerge` runs. `trunk-hold.py`'s macOS proof is needed only for promotion, which Option B removes. `release.yml` has no platform check before it publishes; R4 adds one.
- **The `next` environment names `trunk` alone.** Its deployment branch policy (id 70424968) allows only `trunk`, and `next.yml` refuses to publish unless that policy names one branch. `npm-release` already names `main`.
- **`main` takes a direct push only through bypass.** Ruleset 28212337 requires a pull request, the merge queue (`merge_method: MERGE`, one entry) and the checks Linux, Workflows, Content and `Trunk hold`. Its bypass actor is the repository admin role, mode `always`. Ruleset 29162164 requires `test-integrity.yml` on `main` and `trunk`, with an organization-admin bypass. Tag ruleset 28211887 lets only the release app write `v*` tags; Option B leaves it unchanged.
- **`LANGSPAN_QUEUE_BRANCH` is `main`.** `promote_queue.rs`, the `Trunk hold` job, `macos-postmerge.yml`, `content.yml` and the reconcile workflow read it. After U3 only the `macos-postmerge.yml` and `content.yml` repository guards read it, and it stays.
- **The 0.57.2 release pull request is open.** #1444 has auto-merge on, but its Linux build was canceled, so it is blocked. npm has `latest` 0.57.1 and `next` 0.57.2-next.20261211051712.ae7533e.
- **No repository `NPM_TOKEN` exists.** Repository secrets are only `RELEASE_APP_ID` and `RELEASE_APP_PRIVATE_KEY`, no environment has secrets, and no workflow reads `NPM_TOKEN` or `NODE_AUTH_TOKEN`. The organization level is unverified (OQ3).
- **release-please is already serialized.** `release.yml` has `concurrency: group: release, cancel-in-progress: false`.
- **hosted_policy is not over-broad.** `docs/security/threat-model.md` justifies each of the 43 paths in `.langspan/promotion.json` as Publishing or Gate enforcement, and `tests/ci_workflows.rs` fails if a publishing workflow runs an unlisted script. Only deleted files come off the list.
- **Python counts.** 201 tracked `.py` files (131 frozen, 2 exempt, 68 runtime). The runtime ceiling in `scripts/ratchets/file-ceilings.tsv` drops by each runtime file U2 and U3 delete.

### Key technical decisions

- KTD1. **One last promotion carries the cutover.** U2 lands on `trunk` and reaches `main` through `langspan promote`, the merge queue and `Trunk hold`, the way #1431 and #1443 did. That keeps `main` behind its full ruleset during the switch. After it merges, `land.json` says `main` and the next landing goes there.
- KTD2. **`Trunk hold` outlives U2 by one unit.** The required check must keep reporting until the owner removes it from ruleset 28212337. Deleting the job first would leave every pull request to `main`, including the release pull request, waiting on a check that never reports. U3 deletes it only after that owner action.
- KTD3. **macOS after merge, coalesced, on `main`.** `check.yml` treats a `main` push as today's trunk push: the full Linux lane, no macOS, one concurrency group in which only the newest push waits. `macos-postmerge.yml` moves from `trunk` to `main` with its existing dispatch, schedule and skip-if-tested logic, so a burst of landings costs one macOS run.
- KTD4. **One green-SHA rule for both channels.** U2 extracts `next.yml` gate 2 (Rust checks, Windows and `macos-postmerge` green on the exact SHA) into `scripts/green-sha.sh`. `next.yml` calls it on `main` commits. `release.yml` adds a `platforms-green` job before `publish` that calls it on the release commit's first parent, dispatches `macos-postmerge.yml` on that SHA if no run exists, and fails closed. A release commit only bumps versions, the changelog and fixtures, so its parent's proof covers the code.
- KTD5. **npm-first `@next` version.** In `next.yml`'s `evaluate` step, read `dist-tags.latest` where `dist-tags.next` is already read, take the higher of it and the target's `Cargo.toml` with the existing `sort -V` idiom, and add one patch. The strictly-above-the-last-`@next` check stays. On a single branch the inversion cannot outlive a merged release, but the rule keeps `@next` above `@latest` when a release lands while a cut is in flight.
- KTD6. **One red issue, renamed `main-red`, and it blocks.** `scripts/ci-main-red.py` becomes the only filer and closer: it already runs per platform on `main` pushes, reruns infrastructure failures and closes on green. U2 makes it apply the `main-red` label, feeds it macOS from `macos-postmerge.yml`, and deletes the two `trunk-red` jobs (in `check.yml` and `macos-postmerge.yml`) and `trunk-red-close.yml`. `land-tier1.py` refuses landings while a `main-red` issue is open, and accepts exact reverts carrying `Fixes-main-red: #N` (and the old trailer for issues opened before U2).
- KTD7. **The WIP limit moves to the landing queue.** `trunk-hold.py wip-limit` counted open pull requests. After U2, agent work opens no pull requests, so the count measures nothing. `langspan land`'s queue serializes landings. The lead's lane cap and the six-job build cap stay in `flow_policy`. LangSpan's own intent and collision checks replace the one-open-change-per-hot-component rule. `docs/development-process.md#work-in-progress` says so.
- KTD8. **hosted_policy survives in place.** `next.yml` gate 4 still pauses `@next` for owner review when a publishing or gate-enforcement root changes, so the list stays. The file keeps its name, `.langspan/promotion.json`, and its `hosted_policy` key, because `next.yml`, `tests/ci_workflows.rs`, the threat model and `langspan promote` all read them. A rename is churn on a hosted path and waits. Its `jobs`, `full` and `platform` keys are read only by `langspan promote`; they stay until OQ2 is decided.

### High-level technical design

```mermaid
flowchart TB
  L[langspan land, Tier 1, onto main] --> C[check.yml on main: full Linux lane]
  L --> M[macos-postmerge on main, coalesced]
  L --> W[windows.yml on main]
  C --> G{green-sha.sh: Linux, Windows, macOS}
  M --> G
  W --> G
  C -->|red| R[main-red issue: landings stop except exact reverts]
  M -->|red| R
  G --> N[next.yml: core = max npm latest, Cargo.toml + 1 patch]
  N -->|hosted root changed| O[owner review]
  N --> P[@next via OIDC]
  O --> P
  G --> Q[release-please PR on main -> tag -> platforms-green -> publish @latest]
```

### Cutover sequence

Each step keeps `main` under ruleset 28212337 and keeps one publishing path open.

1. U1: #1444 merges on today's flow and 0.57.2 publishes. One last merge-back through `langspan promote` puts the 0.57.2 bump on `trunk`.
2. U2 lands on `trunk` through `langspan land`. Landings pause from here until step 4.
3. The owner promotes U2 to `main` through the merge queue. `Trunk hold` still runs and passes on the promoted SHA.
4. Owner action A swaps the `next` environment's branch policy from `trunk` to `main`. `@next` refuses between steps 3 and 4 and resumes at step 4. Landings resume, now onto `main`.
5. The first `@next` from `main` pauses for hosted_policy review. The owner approves it with `policy_reviewed_through` set to the U2 merge commit.
6. Owner action B removes `Trunk hold` from ruleset 28212337. The pull request rule, the merge queue and the Linux, Workflows and Content checks stay.
7. U3 lands on `main`. The next `@next` pauses for one more hosted_policy review, or the owner skips step 5 and covers U2 and U3 with one review after U3.
8. U4 after OQ1's soak: owner actions C and D delete `trunk` and drop it from ruleset 29162164.

---

## Implementation units

### U1. Ship 0.57.2 and lock down npm token auth

- **Goal:** R1, and close the token risk before the cutover.
- **Requirements:** R1.
- **Dependencies:** none.
- **Files:** none. Evidence goes in `.context-audit/state.json` `gate_cursor`.
- **Approach:**
  1. Rerun the canceled checks on #1444 (`gh run rerun 48778495558 --failed`). Auto-merge is already on, and the merge queue and `Trunk hold` take it as before.
  2. Confirm the Release run publishes 0.57.2 and npm `latest` is 0.57.2.
  3. Merge back through `langspan promote`, so `trunk`'s `Cargo.toml` is 0.57.2 before U2 branches from it.
  4. Owner: `npm logout` on the worker host; in the npmjs.com settings for `langspan`, set publishing access to "Require two-factor authentication and disallow tokens"; answer OQ3.
- **Rollback:** none needed. A failed release uses the existing withdraw runbook in `docs/development-process.md`.
- **Hosted policy:** none.
- **Verification:** npm `latest` is 0.57.2, `trunk` contains the release commit, `npm whoami` fails on the worker host.

### U2. Retarget landing and CI to main, and delete reconcile

- **Goal:** R2 to R7, except the `trunk-hold.py` deletion.
- **Requirements:** R2, R3, R4, R5, R6, R7 (KTD1 and KTD3 to KTD8).
- **Dependencies:** U1.
- **Files, by area:**
  - Landing: `.langspan/land.json` (`"onto": "main"`). `scripts/land-gate.sh`, `scripts/land-tier1.py`, `scripts/land-precheck.py` and `scripts/check.sh` read the target from `land.json` instead of the literal `origin/trunk`. `land-tier1.py` reads the `main-red` label and `main` runs (KTD6). `.claude/hooks/issue-close.py` checks `origin/main` and `main` runs.
  - Postsubmit: `check.yml` (the macOS skip, the push concurrency group and the `trunk-decisions` and `trunk-typescript` conditions move from `refs/heads/trunk` to `refs/heads/main`; push branches drop `trunk`; the `trunk-red` job goes). `macos-postmerge.yml` (push trigger, HEAD resolution and ancestor check on `main`; its `trunk-red` job becomes a `ci-main-red.py` call). `windows.yml` (push on `main` only). `scripts/ci-main-red.py` (label `main-red`). Delete `trunk-red-close.yml`.
  - Publishing: `next.yml` (target `main` commits, run in place instead of the kick job's dispatch to `trunk`, require the `next` policy to name `main` alone, KTD5 version rule, call `scripts/green-sha.sh`). `release.yml` (`platforms-green` before `publish`, KTD4). New `scripts/green-sha.sh`.
  - Nightly and housekeeping: `load.yml`, `ledger-nightly.yml`, `ratchet-tighten.yml` (pull requests against `main`), `prune-landed-branches.yml` (`git cherry origin/main`), and the comments in `coverage.yml` and `release-build.yml`.
  - Reconcile deletion: `scripts/watch-merge-queue.py`, `scripts/queue-receipts.py`, `.github/workflows/trunk-hold-watch.yml`, and their references in `scripts/ratchets/scripts-owners.tsv`, `scripts/ratchets/test_trunk_hold.py` (it loads the watcher) and `tests/promote/merge_queue.rs`.
  - Policy and ratchets: `.langspan/promotion.json` (remove the three reconcile paths and `trunk-red-close.yml`, add `scripts/green-sha.sh`), `scripts/ratchets/file-ceilings.tsv` (68 to 66).
  - Tests: `tests/ci_workflows.rs` (branch, trigger, label and version-rule assertions), `tests/land/land_gate_ci.rs` and `tests/land/land_gate_ci/trunk_red.rs` (label and trailer), `tools/gate-checks/tests/file_ceilings.rs` where it names `origin/trunk`.
  - Docs, in the same landing: `README.md`, `AGENTS.md`, `docs/development-process.md` (Definition of Done, Integration, Releases, Work in progress), `docs/adr/0065-delivery-pipeline.md` (amended to a single branch), `docs/security/threat-model.md`.
- **Approach:** keep the `Trunk hold` job and `scripts/trunk-hold.py` unchanged (KTD2). Before the promotion, settle OQ4: from each landing account, `gh api repos/Langspan/LangSpan.dev --jq .permissions.admin` prints `true`.
- **Test scenarios:**
  - `Cargo.toml` 0.57.2 and `latest` 0.57.2 give core 0.57.3. `Cargo.toml` 0.57.1 and `latest` 0.57.2 give 0.57.3. `Cargo.toml` 0.58.0 and `latest` 0.57.2 give 0.58.1.
  - `latest` empty, unreadable or not `X.Y.Z` refuses. A version not above the last `@next` still refuses.
  - `release.yml`'s `publish` needs `platforms-green`, which runs `scripts/green-sha.sh` on the release commit's first parent.
  - No workflow pushes, checks out or dispatches on `trunk`. `check.yml` skips macOS on `main` pushes only.
  - `land-tier1.py` refuses a landing while a `main-red` issue is open and lets an exact revert with `Fixes-main-red: #N` through.
  - No file references `watch-merge-queue.py`, `queue-receipts.py` or `trunk-red-close.yml`. Every hosted path exists and is literal.
- **Rollback:** revert U2 on `main` with `langspan land` (the revert flips `"onto"` back to `trunk`), and the owner reverses action A. `trunk` exists until U4.
- **Hosted policy:** yes. U2 touches `next.yml`, `release.yml`, `macos-postmerge.yml`, `trunk-red-close.yml`, `check.sh`, `land-gate.sh`, `land-tier1.py`, `.claude/hooks`, the reconcile files and `promotion.json` itself. It needs the owner's promotion (step 3) and one `@next` review (step 5).
- **Verification:** a `next.yml` dry run on `main` picks a green `main` SHA with a version above `@latest`. One `langspan land` reaches `main`. Two quick landings produce one `macos-postmerge` run.

### U3. Delete trunk-hold and the WIP limit check

- **Goal:** R7.
- **Requirements:** R7 (KTD2, KTD7).
- **Dependencies:** U2 and owner action B.
- **Files:** delete `scripts/trunk-hold.py`, `scripts/ratchets/test_trunk_hold.py`, `.github/workflows/pr-wip-limit.yml` and the `trunk-hold` job in `check.yml`. Modify `.langspan/promotion.json` (remove `trunk-hold.py`), `scripts/ratchets/scripts-owners.tsv`, `scripts/ratchets/file-ceilings.tsv` (lower by each runtime file deleted), `tests/land/land_gate_ci.rs` (drop the `Trunk hold` assertions), `tests/ci_workflows.rs`, `docs/development-process.md` (Work in progress, and the one-review rule from the owner's 10 Dec review rounds), `docs/adr/0065-delivery-pipeline.md`, `docs/security/threat-model.md`, and `README.md` if it names the check.
- **Approach:** remove the files and every reference. The `promoted_from_trunk` branch in `test-integrity.yml` reads `"onto"` and stays correct; simplifying it can wait.
- **Test scenarios:** no workflow or test fixture names `Trunk hold`. The Python ceiling ratchet passes at the lower count. `tests/ci_workflows.rs` still proves every publishing workflow's scripts are hosted.
- **Rollback:** revert U3 on `main`, then the owner restores ruleset 28212337 from the saved JSON (action B's rollback).
- **Hosted policy:** yes (`check.yml` is the policy's `workflow`; `trunk-hold.py` and `promotion.json` are listed). One `@next` review.
- **Verification:** the first release pull request after U3 merges through the queue with Linux, Workflows and Content only.

### U4. Delete trunk

- **Goal:** R8 closes, and no second branch remains.
- **Dependencies:** U3 and OQ1's soak (one `@next` and one `@latest` from `main`).
- **Files:** none. Owner actions C and D.
- **Rollback:** recreate `trunk` at the U2 promotion's first parent (`gh api -X POST repos/Langspan/LangSpan.dev/git/refs -f ref=refs/heads/trunk -f sha=SHA`) and restore ruleset 29162164 from the saved JSON.
- **Hosted policy:** none.

---

## Owner actions

Save each ruleset before editing it, so its rollback is a `PUT` of the saved file.

- **A (step 4): the `next` environment allows `main` only.**
  - `gh api -X POST repos/Langspan/LangSpan.dev/environments/next/deployment-branch-policies -f name=main -f type=branch`
  - `gh api -X DELETE repos/Langspan/LangSpan.dev/environments/next/deployment-branch-policies/70424968`
  - Rollback: the same `POST` with `name=trunk`, then a `DELETE` of the new `main` policy's id.
- **B (step 6): remove `Trunk hold` from the `main` ruleset.**
  - `gh api repos/Langspan/LangSpan.dev/rulesets/28212337 > main-ruleset.before.json`
  - `jq '{name, target, enforcement, conditions, bypass_actors, rules: [.rules[] | if .type == "required_status_checks" then .parameters.required_status_checks |= map(select(.context != "Trunk hold")) else . end]}' main-ruleset.before.json > main-ruleset.json`
  - `gh api -X PUT repos/Langspan/LangSpan.dev/rulesets/28212337 --input main-ruleset.json`
  - Rollback: `jq '{name, target, enforcement, conditions, bypass_actors, rules}' main-ruleset.before.json > main-ruleset.restore.json`, then the same `PUT` with that file.
- **C (U4): delete `trunk`.**
  - `gh api -X DELETE repos/Langspan/LangSpan.dev/git/refs/heads/trunk`
- **D (U4): drop `trunk` from the test-integrity ruleset.**
  - `gh api repos/Langspan/LangSpan.dev/rulesets/29162164 > ti-ruleset.before.json`
  - `jq '{name, target, enforcement, bypass_actors, rules, conditions: (.conditions | .ref_name.include |= map(select(. != "refs/heads/trunk")))}' ti-ruleset.before.json > ti-ruleset.json`
  - `gh api -X PUT repos/Langspan/LangSpan.dev/rulesets/29162164 --input ti-ruleset.json`

Ruleset 28211887 (release tags) and the npm Trusted Publisher binding stay unchanged, because the publishing workflow files and environments keep their names.

---

## Verification contract

| Scope | Check | When |
|---|---|---|
| U2, U3 | `cargo nextest run --test ci_workflows --test land_gate_ci --test promote` | before landing |
| U2, U3 | `cargo clippy --workspace --all-targets -- -D warnings` (Tier 1 skips clippy) | before landing |
| U2, U3 | `langspan land` Tier 1 (fmt, `cargo check`, gate-checks ratchets, content, gen-docs) | landing |
| U2, U3 | one fresh-context review, up to three rounds because both touch hosted_policy, with test-integrity flags signed off | before landing |
| U2 | `next.yml` dry run on `main`: a green SHA chosen, version above `@latest` | after step 4 |
| U2 | two quick landings on `main` produce one `macos-postmerge` run | after step 4 |
| U3 | the next release pull request merges without `Trunk hold` | after U3 |
| U1 | npm dist-tags, run conclusions and `npm whoami` recorded in `gate_cursor` | U1 |

## Definition of done

- 0.57.2 is `@latest`. A later `@next` and the next `@latest` both published from `main` with no merge-back.
- `trunk` is deleted, and no ruleset, environment, workflow, script or hook names it as a branch.
- `trunk-hold.py`, reconcile, `pr-wip-limit.yml` and `trunk-red-close.yml` are gone, with no orphan ratchet row, test or hosted path.
- `README.md`, `AGENTS.md`, `docs/development-process.md`, ADR 0065 and the threat model describe the single-branch flow in the same landings that change it.

### Biggest risks

- **Direct pushes skip `main`'s required checks.** Correctness before merge rests on Tier 1, as it does on `trunk` today, and the `main` badge can now go red where trunk used to absorb it. Mitigation: `main-red` stops landings, and neither channel publishes a SHA that is not green on all three platforms.
- **A red macOS run after a release tag.** release-please creates the tag on merge, so a failed `platforms-green` spends the version number on a draft. Mitigation: the release pull request merges only after its checks pass on current `main`, and the withdraw runbook covers the draft.
- **U2 is one large hosted change.** A wrong branch name can stall `@next`. Mitigation: dry runs on `main` before step 4, and `trunk` stays as a rollback target until U4.

---

## Deferred hardening candidates

These start only when a product feature needs them. Status is from trunk 7822fc3a.

| Candidate | Exists today | Smallest worthwhile step | Key files |
|---|---|---|---|
| Disallowed APIs | gate-checks hard-bans git, SQL and network, and ratchets process, sleep, `SystemTime::now` and stdout. No `clippy.toml` exists. | A core-only `crates/langspan-core/clippy.toml` banning clocks, sleep, `HashMap`/`HashSet` and fs. | `crates/langspan-core/clippy.toml` |
| `[workspace.lints]` and `#[expect(reason)]` | Five copied `[lints]` tables, 186 `#[allow`, 0 `#[expect`. | Consolidate the tables and require `reason=` through `suppressions.rs` at Tier 1. | `Cargo.toml`, `tools/gate-checks/src/rules/suppressions.rs` |
| Deterministic perf budgets | `tests/coordinator/hot_path_bench/bench.rs` is wall-clock only. | An instruction-count bench on the `langspan-core` decision path with a budget file. | `crates/langspan-core/benches/` |
| Warm worktrees (#1249) | Check checkouts are cold (`src/checks/integrate.rs` `with_checkout`). | A per-lane target cloned from a warm one with APFS clonefile; never share a live target. | `src/checks/integrate.rs` |
| Claim fencing (#1197) | The per-task claim `epoch` is never shown to callers. | Return `claim_epoch` on claim and refuse verify/done on a mismatch. | `crates/langspan-core/src/ledger.rs` |
| Windows cross-check | Native `windows.yml` runs but is not required. | `cargo check --target x86_64-pc-windows-msvc` in the Linux lint job. | `.github/workflows/check.yml` |
| Post-release fuzz-and-fix loop | Absent. | Read-only pull request shadow mode for 2–4 weeks, with span deduplication, a failure-class allowlist and a 3-PR/hour breaker. | none yet |
