# ADR 0054: The landing gate is declared in the repository

**Amended 24 December 2026.** `langspan land COMMIT...` is the only landing.
Batches in files, baselines, quarantine, `--submit`,
`--ready`, `--alone`, `close_issue` and `issue_ci` were removed. The gate read
from the integration branch, its checkout and its environment stand. See
[checks and landing](../usage/checks-and-landing.md#land-your-own-commits-under-the-repositorys-gate).

**Amended 23 December 2026.** Promotion and "Stop the line" were removed: see
[Promotion removed](#promotion-removed-23-december-2026). The gate and landing
sections stand.

**Status:** Superseded for delivery by: [ADR 0065](0065-delivery-pipeline.md#earlier-clauses-superseded-in-this-repository),
4 December 2026, in part: the strict gate with full pull request parity
before the push, a gate script taken from the candidate, the single
overwritten log, the promotion rule, the health read in "Stop the line" and
the full gate under the turn on a merge-back. The repository still declares
its own gate, and the merge choice recorded here stands.
Implementation decision, 28 November 2026
([issue #725](https://github.com/Langspan/LangSpan.dev/issues/725), part of
[issue #682](https://github.com/Langspan/LangSpan.dev/issues/682)). Builds on
[ADR 0007](0007-check-evidence-integration-and-landing.md) (checks bound to
exact trees, the push turn) and
[ADR 0046](0046-shared-checkout-by-default.md) (the shared checkout).

**Amendment (4 December 2026, owner P0,
[issue #1184](https://github.com/Langspan/LangSpan.dev/issues/1184)).**
The repository declares a 60-second Tier 1 on the exact combined tree.
This supersedes the requirement below to run every CI check and the full
suite under the push turn. A failed Tier 1 step or timeout refuses the
push. Every trunk push runs Tier 2 on GitHub. A red issue holds the line
for an owner-directed revert through the same gate. Promotion pull
requests require the full suite. The budget and measurements are in
[ADR 0061](0061-land-gate-matches-ci-full-lane.md#presubmit-and-postsubmit).

**Amendment (9 December 2026).** The wire types and the `event_vectors` and
`tolerant_responses` tests moved into `langspan-core`, and `langspan`
re-exports the types. The wire-contract lane runs those tests on
`-p langspan-core` with a 55-second limit. Tier 1 uses one 59-second budget
for every change. `.langspan/land.json` sets `timeout_s` to 60. This amendment
supersedes the 8 December 2026 owner decision that raised the wire lane to 120
seconds, Tier 1 to 124 seconds and `timeout_s` to 130 while those tests
rebuilt `langspan` (57 to 75 seconds with every local build slot held).
Measured on an Apple M5 Max MacBook with a fresh empty Cargo target directory
and no other build running (one sample each): building and running the wire
tests cold took 35.1 seconds on `-p langspan` at commit `a5421f75` (before the
move) and 15.0 seconds on `-p langspan-core` with the move applied to
`a5421f75`. On the same machine (one sample each) with the move applied to
`a5421f75`, the Tier 1 gate took 37.1 seconds cold and 15.6 seconds warm. The
wire lane took 37.0 seconds in that cold run because it waited on the build
lock held by `cargo check`.

**Build-state retention (14 December 2026, #1581).** A gated landing keeps up to
eight cached checkouts per state directory. It evicts idle entries older than
48 hours and makes room in least-recently-used order. A gate holds its entry
lock through the build. When every slot is busy, a new gate uses a temporary
checkout. Full verification clears its private Cargo target above 40 GB
(`LANGSPAN_PROOF_TARGET_CAP_BYTES`) while holding the verifier lock.

Before building, both paths require the smaller of 10 GB and 10% of the state
volume's total size to be free. `LANGSPAN_STATE_FLOOR_BYTES` overrides this
minimum in bytes. Under pressure they reclaim unlocked checkout
caches, then the idle proof target, and measure free space again. A refusal
reports the remaining free bytes and the sizes of the checkout, proof and
journal areas. Limits use decimal bytes.

## Context

Sessions in a shared checkout commit their own lines with `commit --mine`
and then have to put those commits on the integration branch. On 28
November 2026 the dogfood setup did that with a hand-written script. Each
gate the script lacked and CI had let a failure through for hours: the
TypeScript client tests, the content check, fixed sleeps, a ratchet test
that ran only in CI's full lane, and clippy on one crate only. Tolerating a
test that "already fails on trunk" let one break ride through every later
landing. A push lock held by a session that had ended blocked everyone.

`land --rebase --check-again -- COMMAND` already had the coordinator's push
turn, the check on exactly the combined tree, and a push that is never
forced. It took branches, though, and each caller named its own check
command, so the check could drift from CI and from other callers.

## Decision

**`langspan land COMMIT...`, without `--onto`, lands a session's own commits
under the gate the repository declares in `.langspan/land.json`.**

```json
{"version": 1, "onto": "trunk", "remote": "origin", "gate": ["sh", "scripts/land-gate.sh"], "timeout_s": 1800}
```

- **One command, declared once.** `gate` is one command, run without a shell
  in the result's own checkout. A repository that wants several checks lists
  them in a script, and its CI runs the same script or the same steps, so
  landing and CI read one list. `remote` defaults to `origin` and
  `timeout_s` to 1800 (1 to 3600). Another `version`, a missing or empty
  gate, a name Git could read as an option, more than 64 words or a word
  over 4096 bytes is refused, so a misspelt `gate` alone is refused as
  missing.
- **Keys from a later release (issue #1202, 10 December 2026).** The file
  is read from the integration branch, so a key added there reaches every
  lander, whatever release it runs. Until this change any key a build did
  not know was refused, so adding one, such as `quarantine`, refused every
  landing by an earlier release. Now a top-level key this build does not
  read is ignored, and `land` logs a warning that names it (at most eight
  names, each cut to 64 bytes). A key whose silent ignoring would make a
  landing less safe, such as a list of protected paths, comes with
  `"requires": "MAJOR.MINOR.PATCH"`, the earliest release that reads it.
  An earlier build refuses the file, and so does the push hook, naming the
  release to install: `.langspan/land.json at REV requires LangSpan X.Y.Z
  or later, and this is A.B.C; install LangSpan X.Y.Z or later, or change
  it at REV`. A pre-release counts as earlier than its release, and a
  `requires` that is not three numbers is refused. Add the key and its
  `requires` together, in or after the release commit, never before:
  trunk builds carry the last release's version until the release commit,
  so an earlier `requires` makes every trunk build refuse, the lander's
  included. An unknown key that matches a known key ignoring case, or is
  one insertion, deletion, substitution or swap of adjacent letters from
  one, is refused as misspelt, since ignoring it could drop a guard
  (`requries`) or land elsewhere (`remot`). The refusal names the key it
  resembles and says to fix the key at REV, or to upgrade if a later
  release reads it. So `gate_` beside `gate` is refused too, and a later
  release must not add a key that close to an existing one. A key that
  changes meaning still bumps `version`. Every optional key before this change
  fails safe when ignored: without `quarantine` no flaky test is excused,
  and the promotion keys only change what `promote` does. Releases up to
  0.56.0 still refuse a key they don't know. Tests:
  `tests/land/land_gate/land_json.rs`.
- **Read from the integration branch.** `onto` and `remote` are read from
  the checkout's `HEAD` commit. The gate is read from the integration branch
  as fetched, never from the commits being landed, so a commit can't change
  the gate it lands under. A gate change takes effect after it lands.
- **The landing.** The commits are cherry-picked, oldest first, in the
  object database onto the fetched branch, author and message kept; a commit
  whose change the branch has is left out. That chain then goes through the
  `land --rebase --check-again` path: the push turn, a fetch once the turn
  is held, the gate on exactly the result, a fast-forward push, and up to 3
  attempts when the branch moved. The shared checkout's working tree, index,
  `HEAD` and branches are not changed.
- **Strict.** Only a passing gate lands. A test that fails on the branch
  already fails the landing too; nothing compares against the branch's own
  result.

**Amended 4 December 2026.** Under D1 and #1153, read the gate script itself,
selection rules, quarantine list and full verifier command from the fetched
integration base. Run that policy against the candidate. A policy change first
governs the next landing. A selected failure holds the push even if the base also
fails. The cached full result for the exact base helps diagnose it (#1180). Under
D5 a named flaky test can stop blocking Tier 1 only while its issue is open, for
at most 14 days. Keep the failure visible and run and report the test in Tier 2.
[ADR 0061](0061-land-gate-matches-ci-full-lane.md)

**Amended 20 December 2026 (#1886, owner decision).** The policy checkout of
the base holds only `.langspan/`, the gate script's own directory and the
paths `land.json` lists under `policy`, not the whole base. A gate script
that found the project root from `$0` had tested that full base checkout
and passed on a candidate it never ran; a team's integration branch broke
on such a pass. With nothing but policy files there, such a gate fails. A
gate that reads other base files lists them under `policy`. The checkout is
checked against the base: its files match their index, and its index adds
or changes nothing the base lacks.

- **Fail closed.** Without the coordinator there is no push turn and no
  landing. A checkout that is not a registered workspace is refused.
- **The real error first.** Each gate writes an owner-only log named for
  its time and combined tree. `STATE_DIR/land-gate-WORKSPACE.log` also opens
  the latest run. When the gate fails, its first error lines (a compiler
  or lint error, a format diff, a failing test and its panic message, a
  script's refusal), at most 12, and its last line are printed before the
  outcome line, then where the whole output is. With no error line found,
  its last 12 lines are printed instead.
- **A stale turn.** The turn records the session that holds it and lasts
  60 s from each renewal. The landing renews it every 20 s while it works,
  the gate included, so a landing whose process ended leaves the turn for at
  most 60 s, not the gate's whole `timeout_s`; the next landing in line then
  takes it. Renewing is the holder asking for its own turn, never liveness:
  a turn that has ended is not brought back, and the landing that lost it
  pushes nothing. Renewing stops once every attempt's budget, the gate's
  `timeout_s` included, has passed, so no turn is held without a limit.

## Consequences

The script-origin and full-lane bullets below describe the November gate.
The 4 December decision moves script selection to the fetched base and full
verification to the promotion boundary.

- The commands agents run to land are the ones the repository reviewed.
  A commit can still change the script the gate runs, as it can change any
  code CI runs: the gate guards against mistakes, not against a hostile
  session, and review of the integration branch remains the control.
- The first `.langspan/land.json` of a repository reaches its integration
  branch by another route (a pull request or `ship`), because landing reads
  the gate from that branch.
- Landings reuse a detached checkout for the same workspace and target.
  Git restores the candidate and removes untracked and ignored files before
  the gate runs. Unchanged sources keep their modification times. A
  repository can keep build output outside this checkout through its own
  settings, such as `CARGO_TARGET_DIR` in the caller's environment.
  [Issue #1181](https://github.com/Langspan/LangSpan.dev/issues/1181)
- The 1 December gate ran the full CI build and six shards locally after
  full-only failures escaped in November. The 4 December amendment moves
  that coverage to trunk postsubmit and promotion.
- **Closing what landed.** An integration branch is often not the default
  branch, where a host closes an issue on `Fixes #N`. An optional
  `close_issue` command, read and bounded like the gate and required to
  name `{issue}`, runs once a landing is pushed, for each issue a landed
  commit's message closes with a GitHub keyword, with `{issue}` and
  `{commit}` (the landed commit) replaced. LangSpan doesn't talk to an issue
  tracker itself; this repository's command is `gh issue close`. A failure
  doesn't undo the landing; it is reported as not closed.
- **The session's own commits by default.** `commit --mine` writes the
  session's ID into the reflog message of the branch move it makes
  (`langspan commit --mine SESSION`), so Git itself records which session
  made which commit, on this machine. `land` with no commits named takes
  the session's commits on `HEAD` from that reflog and leaves out each one
  `git cherry` finds an equivalent of on the fetched branch, such as the
  copy an earlier landing made, oldest first. Commits made before this, or
  by plain `git commit`, are named by hand.

## Promotion

**Superseded** by [Promotion removed](#promotion-removed-23-december-2026); kept as
the record of what was built.

Decided 29 November 2026 ([issue #727](https://github.com/Langspan/LangSpan.dev/issues/727)),
replacing the dogfood setup's script that kept one pull request from `trunk`
to `main`. This changes [ADR 0024](0024-write-check-and-landing-depth-beyond-the-launch-bar.md)'s
row F8: LangSpan now opens that one pull request when asked.

**`langspan promote` keeps one pull request from the integration branch to
the remote's default branch, and `--merge` asks GitHub to merge it once
every check on its head has passed. It pushes nothing, unless the
repository asks for snapshots (below).**

- **What it lists.** The integration branch's commits that the default
  branch lacks and that no merged promotion took, merge commits left out.
  A merged promotion is any of the last 100 pull requests merged into the
  default branch whose head commit is in the integration branch's history,
  whatever branch carried it (this repository promotes through snapshot
  branches such as `milestone/SHA`). A squash merge leaves the branch's
  commits off the default branch for ever, so counting from the default
  branch alone listed 180 commits on 29 November 2026 where 19 were new.
  If a recorded head was rewritten, a commit with the same tree places it.
  An unplaceable head from the same repository's integration branch or
  snapshot (`promote/<12 hex digits>` or the older `milestone/<8 hex digits>`)
  leaves the pull request for review. A fetched release, dependency update,
  or fork branch can leave unrelated objects in the local Git database.
  Their presence alone provides no evidence of a lost promotion.
  Without such a pull request, it counts from the default branch. The body lists each commit's ID and subject, and
  a `Fixes #N` line for each issue a listed commit closes, read as `land`
  reads them, so GitHub closes them when the pull request merges into the
  default branch. The title is `Landed on ONTO: N change(s)`.
- **Where.** `onto` and `remote` come from `.langspan/land.json` at `HEAD`.
  The default branch is the one the remote's `HEAD` names, and the
  repository is `OWNER/NAME` from that remote's `github.com` URL. An
  integration branch that is the default branch has nothing to promote.
- **One pull request.** The open one from `onto` to the default branch gets
  the new title and body, unless they already say this; with none open, one
  is opened. With nothing new, none is opened.
- **Merging.** Only with `--merge`, only when GitHub's head for the pull
  request is the integration branch's commit just fetched, and only when
  every check and status GitHub reports on it completed with success,
  skipped or neutral. No check at all is not a pass. The merge uses
  `gh pr merge --match-head-commit HEAD`, so a landing that arrives
  meanwhile is never merged unchecked. The default branch's own rules
  (reviews, required checks, a merge queue) still decide; LangSpan has no
  route that pushes to it. A failed check exits 1. While a check the default
  branch's rules require still runs, `--merge` asks GitHub to auto-merge at
  that head (`--auto` with `--match-head-commit`), so GitHub's merge rule,
  which waits on the same required checks, decides when; a run then exits 0
  and nobody has to run it again (1 December 2026). When the rules can't be
  read, a running check exits 7 and nothing is asked.

**Amended 4 December 2026.** For this repository, opening or merging a promotion
requires a full Tier 2 pass for the recorded `trunk` or snapshot tree. Verify the
head again at merge, including for automatic promotion. A skipped, neutral,
partial or wrong-tree result cannot supply that pass. Keep required reviews and
GitHub checks on the matched head. D4 keeps `Linux` required before merge. For
each otherwise eligible promotion, record when it could have merged without
`Linux` and whether the later Linux result disagreed. Revisit only if the observed
wait is material and Linux-only failures fit an owner-set budget for a narrow,
reversible class of change.
[Owner decision on #1188](https://github.com/Langspan/LangSpan.dev/issues/1188#issuecomment-7416155362)

- **Through the owner's `gh`.** As for the Value view and `close_issue`,
  LangSpan keeps no GitHub credential. `--dry-run` prints the title and body
  and changes nothing.

- **Small batches** (29 November 2026, [issue #740](https://github.com/Langspan/LangSpan.dev/issues/740),
  part of #738). `promote` has no minimum batch and no schedule: `--merge`
  asks for the merge the first time every check has passed. Each run
  reports its batch: the landings it carries, and the oldest of them by
  committer time, which `land` sets when it replays a commit, with its age.
  The body records the size, the oldest landing's ID and its committer time
  as Git gives it, not its age, so the same batch keeps the same body. Above `max_batch` in
  `.langspan/land.json` (default 20) it warns, in the output and the body;
  it still promotes, because holding a batch back would only grow it.

A person or a loop runs `promote`. Nothing runs it on a timer, and it
doesn't merge the default branch back into the integration branch.

- **After a landing** (1 December 2026). With `"promote": true` in
  `.langspan/land.json`, the landing that pushes a batch runs
  `promote --merge` itself once the batch's issues are closed, so a landed
  commit no longer waits for someone to promote it: that wait was the
  largest delay between trunk and a release. The rules above still decide
  whether it merges. A promotion that fails is reported and leaves the
  landing in place; a refused landing promotes nothing. The default stays
  `false`, so a repository opts in.

## Stop the line

**Superseded** by [Promotion removed](#promotion-removed-23-december-2026); kept as
the record of what was built.

Decided 29 November 2026 ([issue #739](https://github.com/Langspan/LangSpan.dev/issues/739),
part of #738).

**While the integration branch is red, `langspan land` holds every commit
that doesn't declare it fixes the failure. The hold lifts when a promotion
passes.**

**Amended 4 December 2026.** Under D1, a failed Tier 2 run stops ordinary landings
even before a promotion exists. Recheck the hold after acquiring the turn. Bisect
from the last full green with selection off. Push a new commit reverting the
breaking landing through the turn and Tier 1. Require a passing full result on the
repaired tree to clear that failure. An older green promotion, interrupted
verifier or fix trailer cannot clear it. Revisit if a red tree admits ordinary
work, an omitted test reaches `main`, or a landing can narrow its own checks.
[Tiered verifier](https://github.com/Langspan/LangSpan.dev/issues/1184)

- **Red and green.** When `promote` reads the pull request at the
  integration branch's fetched head and a check on it failed, or every one
  passed, it records that verdict with the coordinator as the check
  `promotion` on that commit. A running check records nothing, so the line
  stays as it was. The coordinator keeps the newest `promotion` record of a
  workspace even past its 64-record bound, so other checks cannot reopen a
  stopped line. Without the coordinator, `promote` says it recorded nothing.
- **What a landing reads.** The newest `promotion` record, across this
  coordinator's workspaces, whose commit is in the history of the
  integration branch as fetched. A record about another branch or
  repository is not in that history. Git failing to answer stops the
  landing rather than letting it through.
- **The fix.** A commit lands while the line is red only if its message has
  a line `Fixes-promotion: COMMIT`, COMMIT being at least 7 hexadecimal
  digits of the red commit's ID. Only those digits are read from the
  message, which is repository text. Every commit of the landing must have
  it. The fix's own run is the next promotion: green lifts the hold, red at
  the new head needs a fix naming that commit.
- **Held, and told.** A held landing takes no push turn and pushes nothing.
  It exits 7, as when it doesn't get the turn, and names the red commit,
  the commits not declared and both ways forward: a passing promotion, or
  the line. With a session, it is recorded as a `landing_held` refusal of
  the files the held commits change, so it shows in that session's lane in
  the Live view and in `today`, and the dashboard's records show
  the promotion's verdict. A frozen protocol version reads no such refusal
  (capability `landing_held`).

- **Queued, not blocked** (issue #814). A held landing with a session is
  kept as a file in the state directory's `land-queue/`, named by a digest
  of the session and commits, and `land` returns at once with exit 7. When
  `promote` records a passing verdict it runs the queue oldest first, each
  through the gate as any landing, and sends the queuing session a message
  with the result (landed, conflict, gate failure); a landing that finds
  the line stopped again stays queued with those behind it. Each one that
  ran leaves a record in `land-queue/ran/` (the newest 256 are kept), and
  the Value view shows the queue, how long each landing waited and how it
  ended.

The hold is read before the turn is taken, so a verdict recorded while a
landing waits in line applies to the next landing. It holds landings
through this coordinator only: on another machine, `land` doesn't know the
verdict until that machine's own `promote` records one.

## Batches

Issue #886, 30 November 2026. On this repository the gate is CI's full lane,
about 13 minutes of build and 45 of tests, and one landing at a time capped
nine agents at about 20 landings a day. Landings are now recorded before
they wait for the turn, and the turn's holder gates all recorded landings in
one run, splitting a failing batch in halves until the landing that breaks
it is found. That keeps the gate as thorough as it was and keeps a breaking
change from holding back the rest. The cost is a gate run per half when a
batch fails, at most 15 for a batch of 8; a merge queue that tests batches
speculatively in parallel would be faster, and needs more than one machine's
worth of builds.

Issue #1936, owner decision of 21 December 2026. Batches only form when
landings wait together, and a lead with five workers still ran one `land`
at a time, each waiting out a 17 to 20 minute gate while other handed-off
commits were ready. `land --ready` lands every commit handed off to the
lead (`commit --mine --handoff`) that the integration branch lacks, one
landing per producing session, all recorded before any waits, so one run
gates them. A plain `land` is refused while any is ready, naming them and
the `--ready` command; `--alone`, already the deliberate way past an
unnamed unlanded parent, also lands past ready handoffs. Refusing rather
than warning makes serial gating take a typed flag. Ready handoffs are read
from the `commit-handoff` messages the coordinator keeps (since 24 December 2026 in
its event log), so no record or wire format changed; an older handoff is not
counted and is landed by name.

## Snapshots and release titles

Issue #877, 30 November 2026. On this repository a landing arrives every few
minutes and CI's full lane takes half an hour, so a pull request from `trunk`
itself never kept one head long enough to pass, and its "Landed on trunk"
title made release-please skip five promotions. With `"snapshot": true`,
`promote` pushes a new branch `promote/COMMIT` at one head and opens the pull
request from it; the branch is never moved or forced, and a failed one is
closed and replaced by the newest head. The title is conventional, and
`"commit_override": true` lists each landed conventional subject for
release-please. A change to this repository's CI, merged on its own, gives a
pull request from a `promote/` branch the full lane, so main's required checks
are the full lane's; until then a snapshot runs the pull-request lane. Pushing
a branch is a new write to the remote; the threat model's promotion section
bounds it.

Squash promotion gives the default branch a new commit. Release tooling can
then change files on that branch. Before opening a promotion and after
merging one, `promote` brings the default branch back to the integration
branch under the same push turn as a landing. It keeps the integration
branch's side of content and change-versus-delete conflicts. Other conflicts
require a person to resolve them. A red line holds this write while the
command can still read checks and record a new verdict. If a previous
snapshot conflicts with the default branch, a new integration head that
contains the default branch can replace it.

On 4 December 2026 the owner approved merge commits for promotions.
`promote --merge` and the follower use `gh pr merge --merge` so the
checked head stays in the default branch's history. If GitHub settings
allow squash and disallow merge commits, they report the restriction and
use `--squash`. Merge-back still uses the promoted head to reconcile older
squashes and new squash-only promotions. [Owner decision, #1248](https://github.com/Langspan/LangSpan.dev/issues/1248).

The release workflow pins release-please-action v5.0.0, which uses
release-please 17.6.0. A read-only replay used the two-parent commit that
GitHub CI tested for promotion #1149 (`7ba3a2b6`, parents `362a6924`
and `e4a64631`). The replay associated that commit with the promotion PR
and used the workflow's config and manifest at that commit.
`Manifest.buildPullRequests()` read six commits since v0.49.0. GitHub's
default merge message repeated the conventional PR title as a third fix.
With LangSpan's subject `Merge promotion into main` and body `Promoted
head SHA`, the changelog selected v0.49.1 and listed each fix once,
`e4a64631` and `98c7b881`. With the configured commit override in the
same PR body, the replay produced eight entries for two fixes. Only squash
promotions include that override. The original production run used a squash.
[Promotion #1149](https://github.com/Langspan/LangSpan.dev/pull/1149),
[CI checkout](https://github.com/Langspan/LangSpan.dev/actions/runs/47275788276),
[release workflow run](https://github.com/Langspan/LangSpan.dev/actions/runs/47331369916).

The merge is gated (1 December 2026). Four of the six promotions whose head
was such a merge failed their checks that day, and neither of the two whose head
was a landing did, because the merge was the one commit on the integration branch
that no gate had run on: a release's version bump and fixtures met new code
there first. When the merge's tree differs from the integration branch's,
the gate in `land.json` now runs on exactly that merge before it is pushed;
when it fails, nothing is pushed and `promote` reports `gate_failed` with the
gate's log. A merge that keeps the integration branch's tree, as merging back
a snapshot promotion does, already passed that gate and is pushed without it.

**Amended 4 December 2026.** A merge-back that changes the tree takes the push
turn and passes Tier 1 before push. Run Tier 2 afterward. An identical tree can
reuse its applicable tree-bound evidence. Recheck evidence that depends on
history, platform or policy when those inputs change.

### Pull requests to main and merge-back reporting

3 December 2026. Feature pull requests went straight to `main`, bypassing
the landing gate, and landed work on `trunk` fell behind releases. All
work in this repository lands on `trunk`; AGENTS.md states the flow.

4 December 2026, owner decision: no CI check on a pull request's source
branch. Unless required, it only marked a pull request red; the cause was
agents not knowing the flow, which AGENTS.md now states, and the report
below shows any drift. Revisit if pull requests bypass `trunk` again.

On each push to `main`, CI reports outstanding merge-back work in an
issue, including conflicting paths. The release app has authority for
releases. Giving CI a writer for `trunk` and access to the landing push
turn and gate requires a separate owner decision. The promotion follower
continues to merge back under the push turn. The manual sync command is
`langspan ship trunk --sync`.

**Amended 4 December 2026.** Keep the owner's decision against a CI rule on the
source branch of every pull request. Check the recorded `trunk` or snapshot tree
when promoting. On a push to `main`, report a feature change that bypassed
`trunk`, identify its tree and link the remedy. Exclude the authorized release
workflow. This report detects an out-of-band merge after it happens. Reopen the
branch-protection choice with the owner if a feature bypass recurs.

## Promotion removed, 23 December 2026

The owner removed promotion. LangSpan lands on the branch `.langspan/land.json`
names and does nothing after the push. What stopped the line was the newest
`promotion` check record: `promote` wrote it, and so could a person's
`langspan check run --name promotion`. No landing onto the branch wrote one
without them, so stop the line, `Fixes-promotion:` and the deferred landing
queue went too. A check named `promotion` is now a check like any other.

Why: the feature carried one branch to another, which a repository that lands
on its default branch doesn't need, and this repository stopped needing it on
11 December ([ADR 0065](0065-delivery-pipeline.md#amendment-one-branch-11-december-2026)).
It was one of the largest parts of the landing code.

- `promote`, `snapshot`, `commit_override`, `max_batch` and `repair_checks` in
  `land.json` are named as keys LangSpan does not read, and ignored (24 December
  2026). What promotion left in the state directory is not read.
- `ship` is gone: the line is the way to land. The full verifier in `.langspan/promotion.json` still explains a landing's
  failed tests.

Revisit if users whose default branch takes only pull requests ask for a way
to open them.

## What comes meets main, 24 December 2026

The lander checks everything on the line at once. If that fails, it looks for
the longest start of the line that passes, lands it, and checks the next piece
once more before it takes that piece off. A piece is only taken off when main,
or the line before it, passes in the same round.

If no start of the line passes, it checks main itself. If main fails too, it
checks the remaining starts, newest first, because one of them may be the
repair. A commit counts as failing when it failed twice on this main, since the
first time may have been the machine's fault. When both main and everything on
the line have failed twice, the lander rests. It starts again when something
changed.

All the lander remembers is how often each commit failed on this main. It
forgets that when main moves or passes.

| Main | Nothing comes | A good piece | A bad piece | A repair, then a bad piece | Main moves |
| --- | --- | --- | --- | --- | --- |
| Passes | What waits lands | Lands with the rest | Taken off, the rest lands | Repair lands, the bad piece is taken off | Checked again on the new main |
| Failed once | Checked once more, then rests | Waits with the rest | Waits, nobody is blamed | Repair lands, the bad piece is taken off | Checked on the new main, lands |
| Failed twice, rests | Rests, checks nothing | Checked with main, twice, then rests | The same, nobody is blamed | Repair lands, the bad piece is taken off | Checked on the new main, lands |
| Failed twice, but only the machine was at fault | Rests, checks nothing | All land | Main passes: taken off, the rest lands | Repair lands, the bad piece is taken off | Checked on the new main, lands |

A check that is killed, takes too long or cannot be prepared counts as a
failure in all of this. A full disk does not: then nothing is checked and
nobody is blamed.

The test `what_comes_meets_every_state_of_main_as_the_table_of_adr_0054_says`
walks through every cell and counts the checks.

A bad piece in front of the repair still holds everything, because no start of
the line passes. Main has to be repaired elsewhere, or the bad piece repaired
by its author.
