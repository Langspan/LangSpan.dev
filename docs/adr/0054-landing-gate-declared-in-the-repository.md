# ADR 0054: The landing gate is declared in the repository

**Status:** Implementation decision, 28 November 2026
([issue #725](https://github.com/Langspan/LangSpan.dev/issues/725), part of
[issue #682](https://github.com/Langspan/LangSpan.dev/issues/682)). Builds on
[ADR 0007](0007-check-evidence-integration-and-landing.md) (checks bound to
exact trees, the push turn) and
[ADR 0046](0046-shared-checkout-by-default.md) (the shared checkout).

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
  `timeout_s` to 1800 (1 to 3600). An unknown key, another `version`, an
  empty gate, a name Git could read as an option, more than 64 words or a
  word over 4096 bytes is refused: a misspelt key never drops a gate.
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
- **Fail closed.** Without the coordinator there is no push turn and no
  landing. A checkout that is not a registered workspace is refused.
- **The real error first.** The gate's output goes to
  `STATE_DIR/land-gate-WORKSPACE.log`, owner-only and replaced on each run,
  not to the caller. When the gate fails, its first error lines (a compiler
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

- The commands agents run to land are the ones the repository reviewed.
  A commit can still change the script the gate runs, as it can change any
  code CI runs: the gate guards against mistakes, not against a hostile
  session, and review of the integration branch remains the control.
- The first `.langspan/land.json` of a repository reaches its integration
  branch by another route (a pull request or `ship`), because landing reads
  the gate from that branch.
- A fresh checkout per gate run rebuilds what the gate builds. A repository
  shares build output through its own settings, such as `CARGO_TARGET_DIR`
  in the caller's environment, which the gate inherits.
- This repository's gate, `scripts/land-gate.sh`, runs every check its CI
  runs on a pull request as the workflow writes it, or lists why not, and
  `tests/land_gate_ci.rs` fails when a workflow gains one it lacks. It runs
  CI's full lane too (`scripts/check.sh` with `LANGSPAN_CHECK_LANE=full`:
  every test of the workspace and the workspace's lint, a failed test tried
  twice more as CI's full lane does), not only the fast
  lane a pull request gets: on 28 and 29 November 2026 tests only the full
  lane runs got past a fast-lane gate and blocked every merge into `main`.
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
