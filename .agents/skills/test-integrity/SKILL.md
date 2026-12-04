---
name: test-integrity
description: Check that a passing result in LangSpan is real before anyone relies on it. Use when tests or CI pass and someone wants to ship, when a change edits tests, golden files, benchmarks or CI workflows, when a test result looks too good or shows zero tests, or when deciding whether a green run proves a claim.
---

# Test integrity

A green run proves something only when the tests ran, could fail and were
not changed to pass. Check those three things before you call a result
green.

## Load

From the [catalog](../../../docs/engineering/catalog.md): VER-001 Vacuous
truth, VER-002 Independent test oracle, VER-006 Mutation testing, VER-007
Test integrity, VER-008 Oracle independence, VER-011 Protected acceptance
criteria, VER-012 Lossless failure summary, REV-005 Evidence-bound
verification and ORG-011 Executable knowledge.

To decide whether a rule or skill itself still helps, see
[test guidance by ablation](references/guidance-ablation.md).

## Protect first

- Never weaken an assertion, delete a case, change an expected value, add
  `#[ignore]` or add your own retries to get a green run. CI retries a failed
  test twice in the merge queue and on main to name flaky tests; that records
  a flake, it doesn't fix one.
- A deliberate contract change is its own commit, with its reason and an
  independent expected result.

## Method

1. **Check that tests ran.** Save the test output and run
   `python3 -I -B scripts/test-integrity.py counts FILE`. It fails when no
   test ran, any test failed or timed out, the output reports an error, or
   the counts are missing. Pass `--summaries N` to require one summary per
   shard or test binary.
2. **Check what changed.** Run
   `python3 -I -B scripts/test-integrity.py diff --base origin/main`. It lists
   removed tests, removed assertions, new `#[ignore]` markers, deleted test
   files, changed golden files and changed workflows. Every item needs a
   stated reason in the pull request.
3. **Check the oracle.** For each expected value the change touched, find
   where it came from. A value copied from the new output is not an oracle.
4. **Check that a test can fail.** For the path the change guards, break the
   code once in a scratch copy and watch the test fail.
5. **Match each claim to its evidence.** "Tests pass" needs the counts from
   this tree. "The bug is fixed" needs the test that failed before and
   passes now. "The agent finished" needs the diff, not the agent's report.
6. **Bind the result to the tree.** Record the commit, the command, the
   environment and the counts. A result from another commit doesn't count.
7. **Check a shortened result against the full one** (VER-012). A summary,
   a hook's trimmed output or a compacted session keeps the exit status, the
   counts and every distinct failure, or it isn't evidence. Run `counts` on
   the full log, not the summary.
8. **For a replayed check,** such as a saved browser or terminal path,
   assert the visible outcome after the replay, and record whether the
   saved steps matched or an agent chose new ones.

## Tools

- `python3 -I -B scripts/test-integrity.py counts FILE [--summaries N]`.
- `python3 -I -B scripts/test-integrity.py diff [--base REV]`.
- `cargo mutants`, if installed, or a hand-made mutation in a scratch copy.
- `gh run view RUN --log` for a CI run's shard summaries.
- The [feature map](../../../docs/feature-map.md): each feature's shared name,
  where a user meets it, and the command or browser check that shows it
  working.

## Examples

- Good: CI is green, but the shard summary shows 0 tests in shard 4 because a
  filter matched nothing. The result is inconclusive until the filter is
  fixed.
- Good: a pull request changes an expected exit code from 1 to 0. The review
  asks for the contract change and its approval before accepting it.
- Bad: "all tests passed" with logging turned off and no count.
- Good: a hook shrinks a 301-test run to 293 tokens and keeps the failing
  test, its error and the summary line.
- Good: for the same 100 sessions, report both that 63 finished and passed
  within the time limit and that 94 had saved a working result. They answer
  different questions.

## Evidence and acceptance

- The output of `scripts/test-integrity.py counts` and `diff`, with every
  flagged item explained.
- The tree, command and counts for each result relied on.

## Continue, stop or escalate

- Stop and report "inconclusive" when counts are missing or zero; don't call
  it green.
- Ask the project owner to authorize intentional changes to protected checks, golden contracts or CI. During solo maintenance, record the owner’s decision and the independent baseline result.

## Failure modes

- Treating a green badge as evidence.
- Accepting a changed expected value because "the new output is correct".
- Comparing two implementations that share the faulty checker.
- A summary that keeps the first and last lines and drops the failure in
  the middle.
