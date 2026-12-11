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
  `#[ignore]` or add your own retries to get a green run.
- A deliberate contract change is its own commit, with its reason and an
  independent expected result.

## Method

1. **Check the oracle.** For each expected value the change touched, find
   where it came from. A value copied from the new output is not an oracle.
2. **Match each claim to its evidence.** "Tests pass" needs the counts from
   this tree. "The bug is fixed" needs the test that failed before and
   passes now. "The agent finished" needs the diff, not the agent's report.
3. **Bind the result to the tree.** Record the commit, the command, the
   environment and the counts. A result from another commit doesn't count.
4. **Check a shortened result against the full one** (VER-012). A summary,
   a hook's trimmed output or a compacted session keeps the exit status, the
   counts and every distinct failure, or it isn't evidence. Run `counts` on
   the full log, not the summary.
5. **For a replayed check,** such as a saved browser or terminal path,
   assert the visible outcome after the replay, and record whether the
   saved steps matched or an agent chose new ones.

## Tools

- `bash scripts/gate-checks.sh test-integrity counts FILE [--summaries N]`.
- `bash scripts/gate-checks.sh test-integrity diff [--base REV]`.
- `cargo mutants`, if installed, or a hand-made mutation in a scratch copy.
- The [feature map](../../../docs/feature-map.md).

## Examples

- Good: CI is green, but the shard summary shows 0 tests in shard 4 because a
  filter matched nothing. The result is inconclusive until the filter is
  fixed.
- Good: a pull request changes an expected exit code from 1 to 0. The review
  asks for the contract change and its approval before accepting it.
- Bad: "all tests passed" with logging turned off and no count.

## Evidence and acceptance

- The output of `gate-checks test-integrity counts` and `diff`, with every
  flagged item explained.
- The tree, command and counts for each result relied on.

## Continue, stop or escalate

- Ask the project owner to authorize intentional changes to protected checks, golden contracts or CI. During solo maintenance, record the owner’s decision and the independent baseline result.

## Failure modes

- Treating a green badge as evidence.
- Accepting a changed expected value because "the new output is correct".
- Comparing two implementations that share the faulty checker.
- A summary that keeps the first and last lines and drops the failure in
  the middle.
