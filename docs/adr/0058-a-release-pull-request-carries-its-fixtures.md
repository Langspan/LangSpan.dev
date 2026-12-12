# ADR 0058: A release pull request carries its own fixtures

**Status:** Superseded for delivery by: [ADR 0065](0065-delivery-pipeline.md#earlier-clauses-superseded-in-this-repository),
4 December 2026, in part: "The Linux check is the gate" for a release pull
request, which now also needs full proof on its final merge tree. Fixtures
before the merge, the release app's bounded authority and the tag recheck
stand.
Implementation decision, 29 November 2026. Changes how
[issue #566](https://github.com/Langspan/LangSpan.dev/issues/566) delivers a
release's golden stores ([ADR 0015](0015-version-tolerance.md)) and frozen
lists; what the tests ask of each release is unchanged, and now includes the
version being released.

## Context

Every release adds golden stores, their state snapshots, a frozen
event-type list, a wire-field list and a `RELEASES` row to the tests
(`every_release_has_a_golden_store_directory`,
`every_published_release_has_a_frozen_list`). They were built from the tag
after publishing and arrived in a separate pull request to `main`. The tests
exempted only the version `main` carried, so the next release pull request
needed the previous release's fixtures. On 29 November 2026 four releases
(0.16.1 to 0.18.0) followed each other faster than their fixtures pull
requests merged. Each release left `main` without an older release's
fixtures, `trunk` took that from `main`, and every landing paused until the
fixtures reached both.

Two fixes were weighed:

- **Require fixtures only for releases whose tag is reachable from HEAD.**
  This doesn't help: `main` and `trunk` contain every published tag, so the
  gap between a publish and its fixtures pull request stays. It also makes a
  test's result depend on which tags a clone fetched.
- **Build the fixtures on the release pull request, before the tag.** The
  release pull request's head is `main` plus the version bump, which is the
  code the tag will hold. Fixtures built from it can be committed to it, so
  the version bump and the fixtures arrive in one commit.

## Decision

**The release workflow builds a release's fixtures from the release pull
request and pushes them to it, and the tests ask every release up to and
including the current version for them.**

- `release-pr-fixtures` runs whenever release-please writes its pull
  request and the head lacks the fixtures of the version it carries. It runs
  `scripts/release-fixtures.sh VERSION` on that head with no write token and
  hands a patch to `release-pr-fixtures-push`. With no tag yet, the script
  accepts a head whose `.release-please-manifest.json` names VERSION and
  builds from HEAD's committed tree (`RELEASE_REF=HEAD`).
- `release-pr-fixtures-push` commits the patch onto the head it was built
  from and pushes it to the release branch as the release app, never by
  force. The patch may touch only the paths the script writes. If
  release-please rewrote the branch meanwhile, the push is refused, and the
  run that rewrote it builds the fixtures again.
- `releases::required` includes the current version. A release pull request
  without its fixtures fails, and so can't merge green, and a branch that
  takes the version bump takes the fixtures with it. Publishing turns no
  branch red.
- After publishing, `release-fixtures` runs
  `scripts/release-fixtures.sh --check VERSION` at the tag. It writes the
  frozen event-type and wire-field lists again and fails if either differs
  from the one the tag holds, which happens when the release pull request
  merged behind `main` and its fixtures came from an older commit. A tag
  with no stores (a release pull request merged red) still gets them built
  from the tag, and `release-fixtures-pr` opens the pull request as before.

**Amended 4 December 2026.** Keep the release app's version and fixtures on the
release pull request. Its required `Linux` check must pass before merge. D4 keeps
`Linux` required on promotion pull requests too. The after-merge comparison in
#1188 concerns promotions only. Under the adopted landing policy, a merge-back
that changes the `trunk` tree passes Tier 1 before push and receives Tier 2
afterward. Revisit if release branch protection changes or a tag fails its fixture
check after its pull request passed.
[ADR 0054](0054-landing-gate-declared-in-the-repository.md)

## Consequences

- A release pull request is red from each time release-please rewrites it
  until the push lands, usually the length of one build and demonstration.
  After the fixtures pass, the [release process](../development-process.md#releases)
  determines when the owner or the daily `@latest` train merges the pull request.
- The stores come from a debug build (1 December 2026). The release build's
  thin LTO took 4.8 of the job's 6.4 minutes on 0.33.0, and the tests that
  follow compile the same dependencies again in debug. Debug-only code is
  test switches the demonstration never sets: on one tree, debug and release
  stores differed only in IDs, paths, times, a random prompt number and a
  turn count that varies between runs of either build (8, 9 and 9 against
  9). The release pull request's own checks start from its pull request
  push; the run of `check.yml` the workflow also started there, from when
  its token started none, is gone.
- The Linux check is the gate, so nothing may merge the release pull request
  past it. 0.21.0 showed the cost: an automatic merge with the admin bypass
  took [#850](https://github.com/Langspan/LangSpan.dev/pull/850) 56 seconds
  after it opened, when only the fast checks had passed and Linux was still
  running. The fixtures were pushed six minutes later to the deleted branch,
  which the push recreated, and `main` stayed red until the fallback pull
  request (#857) merged. `release-pr-fixtures-push` now reads the branch
  before pushing: a moved branch gets nothing, and a missing one fails the
  job, so a release merged without its fixtures shows as a failed run.
- The release workflow's concurrency group holds while the fixtures build,
  so a push to `main` in that time, including a release merge, waits for it.
- Golden stores come from the release pull request's head, not the tag. When
  the two differ, the stores are still ones a build of nearly that release
  wrote, and the tests at the tag replay them. The frozen lists are checked
  against the tag after publishing.
- `release-pr-refresh` and the fixtures pull request remain only for the
  fallback.
- Revisit if release-please stops replacing its branch on each update, or if
  pushed commits on its branch start blocking its updates.
