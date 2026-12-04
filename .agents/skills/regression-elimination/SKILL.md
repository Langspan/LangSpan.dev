---
name: regression-elimination
description: Turn LangSpan's past and present defects into tests that would have caught them. Use when asked to turn bugs into property tests, mine issues, commits, rollbacks or CI failures for regressions, investigate a flaky or intermittent test, respond to an incident, or prevent a class of bug from coming back.
---

# Regression elimination

A regression test counts only when it fails on the defective code for the
right reason and passes on the fix. A class of defect gets a property test,
and an intermittent failure gets a root cause, not a retry.

## Load

From the [catalog](../../../docs/engineering/catalog.md): EXE-008 Historical
regression mining, EXE-011 First-principles investigation, VER-005 Property-based testing, VER-006 Mutation testing,
VER-007 Test integrity, VER-008 Oracle independence, VER-011 Protected
acceptance criteria, REV-006 Regression capture, REV-007 Independent
verification, EXE-012 Permanent defense, ORG-001 Inverted pyramid,
ORG-002 Codebase as the prompt, ORG-006 Code over comments, ORG-007
Actionable diagnostics and ORG-016 Post-release outer ring. Load
`invariants-and-concurrency` when the defect involves ordering, retries or
several actors.

## Protect first

- Leave existing tests as they are. A new test adds coverage; it never
  replaces a weaker one silently.
- Declare the range you mine, such as releases v0.40 to v0.46, so the
  denominator is fixed.

## Method

1. **Mine the sources** over the declared range:
   - `git log --oneline --grep '^fix' RANGE` and the commits it names;
   - `gh issue list --state closed --label bug --limit 500`;
   - reverts (`git log --grep '^Revert'`);
   - the CI issue "Flaky tests seen on main";
   - review comments and the owner's corrections;
   - sessions that succeeded after a repeated search or a workaround: the
     step that cost work is a finding too.
2. **Record each defect:** the defective revision, the reproduction, the
   expected behavior, the symptom and the impact. Group defects into classes
   but keep each example.
3. **Reproduce** the defect on its revision, in a scratch worktree, or by
   injecting an equivalent fault into current code.
4. **Write the test** and watch it fail for the intended reason. Then apply
   the fix, or check out the fixed revision, and watch it pass.
5. **Generalize** to a property test when the defect spans inputs or
   schedules, following `tests/parser_properties.rs` and
   `crates/langspan-core/tests/properties.rs`. Assert the strongest property
   available, in this order from weakest: no panic, type preserved, an
   invariant holds, idempotence, a round trip or an oracle. Reject a property
   that can't fail and a filter that discards most inputs. Record the seed and
   case count.
6. **Mutate** the guarded code once and confirm the test catches it. Before
   calling a surviving mutation equivalent, check the types, whether the
   mutated code is reachable, whether its value is used, and whether a test
   can tell the two apart; if one can, write it.
7. **For an intermittent failure,** keep the failing runs, find the
   nondeterminism (timing, ordering, shared state, the machine's home) and
   fix it. Never add a retry to hide it.
8. **Account for every defect** in the range: covered, not reproducible (and
   why) or out of scope.
9. **Place the defense** in the lowest
   [layer of trust](../../../docs/engineering-standard.md#every-failure-leaves-a-permanent-defense)
   that can hold the class: the codebase (an API, a type, a structure),
   then a static check (a lint, a type check, a test), then runtime or
   formal verification, then explanatory text. A debugging session ends in
   a check or an API change, never in a rules line or a code comment.
   Show the new defense failing on a real mistake from history and passing
   a valid look-alike.
   Record why a higher layer was chosen and open an issue for the lower one. The
   [worked example](references/permanent-defenses.md) applies this to seven
   failures from one day's work on epic #1142.

## Tools

- `git log`, `git bisect` and `gh issue list` for mining.
- `git worktree add --detach DIR REV` to reproduce on the defective revision.
- `proptest`, already a dependency, for properties; `cargo +nightly fuzz run
  TARGET` for the fuzz targets in `fuzz/`.
- `cargo mutants`, if installed, or a hand-made mutation in a scratch copy.
- `python3 -I -B scripts/test-integrity.py diff` to show nothing was weakened.

## Examples

- Good: issue #374 traced to tests that each defined their own `git` helper.
  A ratchet in `tests/ratchets.rs` now stops the count from growing.
- Bad: a test written after the fix that passes on both revisions. It proves
  nothing about the defect.
- Bad: marking a flaky test `#[ignore]`.

## Evidence and acceptance

- The inventory with a status for every defect in the range.
- Red and green output for each new test, and the seed and case count for
  each property test.
- A mutation that the test kills.

## Continue, stop or escalate

- Continue until every reproducible defect in the range has a status.
- Record an unreproduced defect and what you tried, then continue with the
  other independent defects in the inventory. Report the missing reproducer.
- Escalate a defect whose correct behavior is unclear: the expected result
  needs the owner, not a guess.

## Failure modes

- Counting a regression covered without reproducing it.
- Testing the symptom's wording instead of the behavior.
- A property so weak it can't fail.
- Losing individual examples while grouping them into classes.
