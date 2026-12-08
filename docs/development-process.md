# Development process

How LangSpan chooses, limits, reviews, lands and releases changes. [Engineering practice](engineering.md) owns how to build each change. The owner approved this process on 2026-11-26.

## Backlog

Every item of work is one GitHub issue: `roadmap` for a capability and `bug` for a defect. The [roadmap index](roadmap.md) is [generated](#generated-files). Choose ready work by [campaign tier](plans/operating-state.md), then by priority label. Break ties with the WSJF scores in `.langspan/wsjf.json`, or else the campaign's order. Set a `size:` label when work starts. Record a decision that is costly to reverse in an [ADR](adr/0001-local-coordination.md). A new wire field adds a named capability, never a protocol version ([ADR 0037](adr/0037-protocol-capabilities.md), [ADR 0015](adr/0015-version-tolerance.md)); a response field added without one gets a row in [the fields added without a new version](usage/retries-and-recovery.md#fields-added-without-a-new-version).

## Agent models

Use Opus at high effort for a large feature one agent owns, security work, a design decision, or a bug in coordination, landing or the store. Use Sonnet at medium effort for everything else. A `model:` label on the issue overrides this choice.

## Work in progress

- Keep at most 5 pull requests open, not counting release pull requests. Keep at least one slot for bugs, review follow-ups or flaky tests.
- Keep at most one open pull request per hot component of the [module map](architecture.md#module-map): `protocol`, `briefing`, `install`, `cli` and `graph`.
- Attend to a pull request older than an hour before you start new work.
- Allow at most one session per roadmap area at a time (the `wip` limit in `.langspan/work-mix.json`). A pull request that moves the work-mix shares says why.

The work-in-progress limits are not yet enforced (owner review). [Deliver value first](usage/value-first-delivery.md) explains the value-first delivery rules.

## Delivery decision

Follow the [current delivery decision](adr/README.md#current-delivery-decision) for landing, trunk verification, promotion and release.

## Definition of Done

A pull request is done when its tests were written first and pass, the docs and the roadmap issue match it, CI is green, and no P0 or P1 review finding is open. Read the macOS result in the merge queue even though it isn't required. Write "Fixes #N" only when the pull request meets every build criterion of issue N. Track real-host evidence in its own `real-host` issue under [#110](https://github.com/Langspan/LangSpan.dev/issues/110).

## Review

A P0 or P1 finding blocks the merge. After two rounds, move the remaining P2 findings to one "Review follow-ups from #N" issue, and work that issue in the debt slot. A pull request that changes a committed state snapshot says which snapshot changed and why.

## Integration

Before you request review or land, run `git fetch origin trunk` and then `python3 -I -B scripts/land-precheck.py HEAD`. Land a new checker exception before the code that needs it. In the shared checkout, run `python3 -I -B scripts/ratchets.py --check .` while workers' changes are uncommitted, and send each failure to the worker who owns the lines. [The landing configuration](../.langspan/land.json) and [desired settings](../.github/desired-settings.json) record the gate and the required checks. While `trunk` or `main` is red, land only its fix ([stop the line](usage/checks-and-landing.md#stop-the-line-while-the-integration-branch-is-red)). Treat a `main-red`, `trunk-red` or nightly issue like a failing check on `main`, and fix it the same day. A failing release workflow can leave a `release-fixtures/TAG` pull request. Land its fixture commit on `trunk` and promote it.

### Generated files

`scripts/gen-docs.py` writes the regions between `<!-- generated` and `<!-- end generated -->`. Edit the sources it names, never the region. `tests/tool_count_in_docs.rs` fails when a table differs from its sources. On a conflict, run the generator on the merged sources. The roadmap index needs the network. Regenerate it in its own pull request with `python3 scripts/gen-docs.py --roadmap FILE`, from `gh issue list --label roadmap` JSON.

### Which tests run when

[`check.yml`](../.github/workflows/check.yml), `scripts/check.sh`, [`.config/nextest.toml`](../.config/nextest.toml) and `scripts/ci-changes.sh` define the lanes, filters, shards, timeouts and retries. Their headers explain each one. The CI time targets are 3 minutes for the fast lane and 8 minutes in the merge queue. They are targets, not gates; `bash scripts/measure-ci.sh` reports them ([evidence](evidence/ci/README.md)). A test seen flaky gets an issue and a deterministic fix the same day. Never rerun the job and move on, and never weaken an assertion. After a full local run, `python3 -I -B scripts/stray-followers.py "$TMPDIR"` fails if a test left a `langspan promote --follow` running. If a macOS documentation test needs another file, update its declaration in [the read sets](../scripts/doc-read-set.py).

### Slow tests

Wait on a condition with the helpers in [`tests/support/mod.rs`](../tests/support/mod.rs), not on a fixed time. `scripts/fixed-sleeps.py` refuses fixed sleeps. To shorten a product delay, use the `LANGSPAN_TEST_*_MS` setting the code reads. Name a test that must still take long `slow_…` so the fast lane leaves it out.

### Coverage

[`coverage.yml`](../.github/workflows/coverage.yml) runs `bash scripts/coverage.sh`, and `scripts/coverage-report.py` holds the floor and its baseline rules. To raise the baseline, run `python3 -I -B scripts/coverage-report.py --write-baseline . target/coverage`. Commit only the rows your change raised or added. Move a file's rows with the file. Give the reason for a lowered row in the pull request.

### Ratchets

`tests/ratchets.rs` runs `python3 -I -B scripts/ratchets.py --check .`. A failure says what grew and what to do. If growth is justified, say why in the pull request and run `--record FILE`. When a number falls, run `--tighten FILE` in the pull request that moved the code. Lower a hand-kept count, such as `OWN_GIT_OR_HOOK_FILES`, in the same pull request.

### Self-hosted runner

The owner's Linux runner (`self-hosted`, `langspan-trusted`) runs only the Linux benchmark dry runs, and only for trusted events. A fork's code could otherwise persist on the machine. `tests/ci_workflows.rs` holds the runner expression. The runner user needs `rustup`, `python3`, `curl`, `sha256sum` and a glibc at least as new as Ubuntu 24.04's.

### Repository settings

[`.github/desired-settings.json`](../.github/desired-settings.json) records the GitHub settings the owner chose, and `python3 -I -B scripts/github-drift.py` reports any drift. Change a setting on GitHub and in the file in the same pull request.

## Releases

release-please keeps a release pull request open on `main` ([`release.yml`](../.github/workflows/release.yml)). Merge it as soon as its checks pass, and hold other merges while they run. The release workflow adds the release's fixtures ([ADR 0058](adr/0058-a-release-pull-request-carries-its-fixtures.md)). Before merging, review the new snapshots and any new `NAMED_` list. If the fixtures job fails, run `bash scripts/release-fixtures.sh VERSION` on the release branch and push the result. [CONTRIBUTING.md](../CONTRIBUTING.md) explains how each title type affects the version.

### Withdraw a release

When `verify-published` fails, the `withdraw` job withdraws the release. For a fault found later:

1. `gh release edit vX.Y.Z --prerelease --latest=false`, then `gh release edit vPREVIOUS --latest`.
2. Start the release notes with a line that says the release is withdrawn, why, and which version to use. Mention a store schema change: the earlier version can't read a store this one wrote, so fix forward.
3. Keep the release and its tag.
4. Land a `fix:` change and release as usual.

If the runner or the network caused the failure, rerun the failed jobs. Then run `gh release edit vX.Y.Z --prerelease=false --latest`.

## Metrics

Review the DORA, flow and quality metrics in each status report: deployment frequency, lead time, change failure rate, time to restore, throughput, cycle time, work in progress, aging, CI feedback time, [person-touches per merged change](usage/person-touches-per-merged-change.md), bugs per feature, escaped defects, flaky tests and open review follow-ups.
