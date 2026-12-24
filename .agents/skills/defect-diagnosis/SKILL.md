---
name: defect-diagnosis
description: Find the cause of a LangSpan defect before changing code. Use when something is broken, crashes, gives the wrong output or fails with an error, and its cause isn't known yet.
---

# Defect diagnosis

A cause is found with a check that fails on the defect, not by reading code.

## Load

From the [catalog](../../../docs/engineering/catalog.md): EXE-011
First-principles investigation, EXE-003 Empirical verification, VER-001
Vacuous truth, VER-002 Independent test oracle, PAR-007 Partitioned diagnosis
and REV-006 Regression capture.

## Protect first

- Redact every secret in the commands, output and captured artifacts you
  show. Keep a credential in the environment, not in the reproducer.

## Method

1. Write one command that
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
   hypotheses. Tag every temporary log `[DIAG-<hex>]`; `tests/quick/skill_rules.rs`
   rejects a committed tag.
7. **When no level can hold that test, that is the finding.** A test at a
   shallower level passes on the defect and gives false confidence. Record
   that the design keeps this defect from being locked down, and take it to
   `software-architecture`.
8. **Clean up.** Delete throwaway harnesses or move them to a marked location. Name the confirmed
   hypothesis in the commit message.

## Tools

- `proptest`, already a dependency, for a property loop.
- `bash scripts/gate-checks.sh test-integrity diff` to show no existing test was
  weakened.

## Examples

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
- For a diagnosis that will drive a fix, a check of a comparable case the
  proposed cause should leave unaffected, and a prediction of what recovers
  once the cause is removed. Have a separate session try to disprove it
  (EXE-005).

## Continue, stop or escalate

- After a refuted hypothesis, test the next. When every hypothesis is
  refuted, write a new list from what the probes showed.
- Escalate when the correct behavior is unclear: the owner sets the expected
  result.

## Failure modes

- A check that fails on a different, nearby defect.
- One hypothesis, chosen first and then defended.
- A regression test that passes on the defective code.

## Source

Adapted from Matt Pocock's `diagnosing-bugs` skill (MIT). The
[source registry](../../../docs/engineering/sources.md#mit-notice-for-mattpocockskills)
carries the copyright and permission notice.
