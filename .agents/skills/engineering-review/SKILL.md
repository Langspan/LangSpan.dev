---
name: engineering-review
description: Review a LangSpan change before it lands, with depth matched to its risk. Use when asked to review a diff, pull request or branch, check release readiness, or decide whether something is ready to merge or ship. Not for writing the change itself.
---

# Engineering review

Review what could break, from fresh context, against the exact candidate.
A finding quotes its evidence; an approval names what was checked.

## Load

From the [catalog](../../../docs/engineering/catalog.md): REV-001 to REV-010,
VER-001 to VER-012, ORG-006 to ORG-009, ORG-013, and the principles of the area the change touches. Read
the [review practices](../../../docs/engineering.md#reviewing-agent-changes)
and the [review policy](../../../docs/development-process.md#review). Load
`test-integrity` for any change to tests, golden files or CI.

## Protect first

- Agent approval never replaces a human review the repository requires, and
  never grants a workspace permission.
- Review the candidate's exact commit. A later push needs a review of the
  delta.

## Method

1. **Classify the risk.** What could a failure affect: copy, output,
   admission, landing, stored state, security or CI? That sets the depth.
   STRIDE applies when a trust boundary moves.
2. **Read the requirement and the diff before the author's rationale.**
   Write down your first concern and a counterexample before reading their
   explanation.
3. **Choose reviewers by what the diff touches.** Correctness always applies.
   Add security for a new boundary, concurrency for shared state, interface
   design for terminal output and verification integrity for test changes.
   Skip a reviewer whose area the diff doesn't touch.
4. **Check the evidence:** the tree, the commands and the executed, failed
   and skipped counts. Run `scripts/test-integrity.py` on the diff.
   Answer each claim from the tool output and the diff, not the pull
   request's description: a judge that believed the agent's report over its
   tool errors approved an email that was never scheduled.
5. **Seek counterexamples.** Try the failure path, the retry, the stale read
   and the empty input. For a costly boundary, predict the result at the
   exact limit before reading the author's tests, then run it. For
   an authorization finding, write down who may perform the operation and
   run one allowed and one denied case through the public entry point,
   then try the same check on the sibling operations.
6. **Write each finding with its evidence.** Start it with the file and line
   it concerns, quoted. Give a confidence of 25, 50, 75 or 100; a finding at
   75 or more without a quoted line drops to 50. Give a severity and an owner.
7. **Report spec and standards findings as two lists.** Spec findings quote
   the issue line: asked for but missing or partial, done but not asked for,
   or implemented wrong. Standards findings cite the documented rule the diff
   breaks. Rank within each list and name each list's worst finding, so a
   change that follows every rule can still fail its spec.
8. **Converge.** Later rounds review the delta and carry unresolved findings
   forward. After three automatic review-and-fix cycles, stop and reassess
   the design and the tests.

## Tools

For host configuration, external commands or dependencies, follow the [boundary review](references/implementation-boundaries.md).

- `git diff BASE...HEAD` and `gh pr diff N` for the candidate.
- `python3 -I -B scripts/test-integrity.py diff --base BASE` for changes to
  tests, golden files and test selection.
- `python3 -I -B scripts/test-integrity.py counts LOG` for each result relied on.
- `docs/security/threat-model.md` for a moved boundary.

## Examples

- Good: a finding that opens with the quoted line of `src/landing/turn.rs`
  that retries a push, says "kill the holder at the retry and the second
  landing pushes over it", and gives confidence 75 and severity high.
- Bad: "Looks good, tests pass", with no tree or counts.
- Bad: a fifth round of the same finding, fixed and reintroduced.
- Bad: an invite check `now > expires_at` and two tests, one before and one
  after 48 hours, written from the same reading as the code. At exactly 48
  hours the expired invite still works and both tests pass.
- Good: a stack of pull requests behind a flag, where the reviewer reads the
  one change a revert can't undo, the schema migration, line by line.

## Evidence and acceptance

- The reviewed commit, the risk class, the findings with their evidence and
  the checks run with counts.
- Unresolved findings carried, with their severity and owner.
- REV-010: when review guidance, a reviewer or a filter changes, run old and
  new on the same known defects and clean changes, with
  `benchmarks/skills/outcomes/review_trial.py`. Report caught and missed
  defects, false alarms, findings the filter dropped and reviews that
  stopped. A filter held back nine real bugs it rated below its threshold.

## Continue, stop or escalate

- Stop at the convergence limit and reassess instead of looping.
- Escalate a high-severity finding the author disputes, and any change that
  needs a human approval, to the owner.

## Failure modes

- The reviewer repeats the author's narrative.
- Stale approval: evidence from an earlier commit.
- Treating agreement between agents as proof.
- Merging on "every required check passed" when none is required: a pull
  request in such a repository merged before CI started.
- Blocking on style while missing the failure path.

Before closing the review, apply [compounding](../compounding/SKILL.md) to what the checks established.
