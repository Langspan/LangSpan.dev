---
name: defect-diagnosis
description: Find the cause of a LangSpan defect before changing code. Use when something is broken, crashes, gives the wrong output or fails with an error, and its cause isn't known yet.
---

# Defect diagnosis

A cause is found with a check that fails on the defect, not by reading code.
Build that check first. The hypotheses, the probes and the fix all run
against it.

## Load

From the [catalog](../../../docs/engineering/catalog.md): EXE-011
First-principles investigation, EXE-003 Empirical verification, VER-001
Vacuous truth, VER-002 Independent test oracle, PAR-007 Partitioned diagnosis
and REV-006 Regression capture.

- When the failure depends on timing, ordering, retries or several actors,
  load `invariants-and-concurrency`.
- To turn the fix into a test that would have caught the defect, load
  `regression-elimination`.
- For a slowdown, load `performance-engineering`: it measures a baseline
  before it bisects.

## Protect first

- Redact every secret in the commands, output and captured artifacts you
  show. Keep a credential in the environment, not in the reproducer.
- Add tests and keep the existing ones as they are (VER-007).
- Force a failure by mutating code or a fixture only in a scratch copy, and
  diff it against a clean copy to show the mutation took effect.

## Method

1. **Build a failing check before any hypothesis.** Write one command that
   reproduces the reported symptom, and run it. Try these routes in order: a
   failing test at the level that reaches the defect; a CLI call on a fixture
   input, compared with a known-good output; a replay of a captured hook
   payload or event log; a minimal harness around the one code path; a
   property loop over random inputs; `git bisect run` between a good and a
   bad revision; the old and new build on the same input. The check is ready
   when it:
   - fails with the reporter's exact error or output, not a nearby failure;
   - gives the same verdict on every run;
   - finishes in seconds;
   - runs without a person.

   Then make it faster and sharper: narrow the test selection, assert the
   specific symptom instead of "didn't crash", and pin the time, the seed and
   the state directory.
2. **Raise the rate of an intermittent failure** instead of waiting for a
   clean reproduction. Repeat the trigger, run copies in parallel, add load
   or narrow the timing window until the check fails often enough to test
   against.
3. **If no check can be built,** stop and report the routes you tried. Ask
   the owner for access to the environment that reproduces the defect, a
   redacted artifact (log, event store, core dump) or permission to add
   temporary instrumentation.
4. **Shrink the failing case.** Remove inputs, callers, configuration, data
   and steps one at a time, and rerun the check after each. Stop when removing
   any remaining element makes the check pass. The small case narrows the
   hypotheses and becomes the regression test.
5. **List three to five hypotheses before testing any,** ranked. Give each a
   prediction that could refute it: "If X is the cause, changing Y makes the
   failure disappear." Sharpen or discard a hypothesis that predicts nothing.
   Put the ranked list in your progress note, where the owner can re-rank it,
   and continue.
6. **Probe one prediction at a time,** changing one variable per probe.
   Prefer a debugger. Otherwise log at the boundary that separates two
   hypotheses. Tag every temporary log with one unique prefix, such as
   `[DIAG-7f3a]`, so one search finds them all.
7. **Write the regression test before the fix,** at the level where the
   defect occurs: two callers if it needs two, the real event sequence if it
   needs one. Watch it fail, apply the fix and watch it pass. Then rerun the
   original, unshrunk check. `regression-elimination` says how to show the
   test fails for the right reason.
8. **When no level can hold that test, that is the finding.** A test at a
   shallower level passes on the defect and gives false confidence. Record
   that the design keeps this defect from being locked down, and take it to
   `software-architecture`.
9. **Clean up.** Search for the prefix and remove every tagged log. Delete
   throwaway harnesses or move them to a marked location. Name the confirmed
   hypothesis in the commit message.

## Tools

- `cargo nextest run --locked TEST` for a focused failing test.
- `git bisect run SCRIPT` and `git worktree add --detach DIR REV` to reproduce
  on an older revision.
- `proptest`, already a dependency, for a property loop.
- `grep -rnF '[DIAG-7f3a]' .` to find the tagged logs.
- `python3 -I -B scripts/test-integrity.py diff` to show no existing test was
  weakened.

## Examples

- Good: a lease count is wrong after a daemon restart. Before anyone reads
  the replay code, a test restarts the daemon in a temporary state directory,
  asserts the count and fails in two seconds.
- Bad: an hour of reading code to build a theory, with no command that fails.
- Bad: a regression test with one caller for a defect that needs two
  concurrent callers. It passes on the defective code.

## Evidence and acceptance

- The failing check's command and its redacted output, before and after the
  fix.
- The shrunk case, the ranked hypotheses with their predictions, and the
  probe that refuted or confirmed each.
- The regression test's failing and passing runs, or the recorded finding
  that no level can hold one.
- The search for the prefix, returning nothing.
- For a diagnosis that will drive a fix, a check of a comparable case the
  proposed cause should leave unaffected, and a prediction of what recovers
  once the cause is removed. Have a separate session try to disprove it
  (EXE-005).

## Continue, stop or escalate

- After a refuted hypothesis, test the next. When every hypothesis is
  refuted, write a new list from what the probes showed.
- Stop and report when step 1's routes give no failing check.
- Escalate when the correct behavior is unclear: the owner sets the expected
  result.

## Failure modes

- Forming a theory before a check fails.
- A check that fails on a different, nearby defect.
- One hypothesis, chosen first and then defended.
- A temporary log left in the commit.
- A regression test that passes on the defective code.

## Source

Adapted from Matt Pocock's `diagnosing-bugs` skill (MIT). The
[source registry](../../../docs/engineering/sources.md#mit-notice-for-mattpocockskills)
carries the copyright and permission notice.
