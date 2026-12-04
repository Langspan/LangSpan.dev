---
name: compounding
description: Codify a lesson in the strongest form LangSpan can verify and reuse. Use when verified work or a concrete observation shows what works or fails, including when a review or a swarm finishes.
---

# Compounding

Treat learning as standing engineering overhead. A task is done when its
lessons are codified or you have explicitly judged why they aren't worth keeping.

## Load

Read EXE-012 and EXE-013 in the [engineering standard](../../../docs/engineering-standard.md#every-failure-leaves-a-permanent-defense).
Use the [catalog](../../../docs/engineering/catalog.md) to find the method that owns the decision.

## Protect first

Record the date and the observation that someone else can inspect. Keep a
reported result attributed to its source. A failed run can establish a
failure even while its cause and fix remain open.

## Method

1. Name the next decision this evidence should change. Search the catalog,
   [sources](../../../docs/engineering/sources.md), tests and issues for the
   same decision under other names. Extend the existing defense where it falls short.
2. Choose the strongest form that covers the class. Try a check or ratchet
   for a detectable pattern, a test for observable behavior, or a type that
   rules out the invalid state. If the product must own the decision, link
   or file a GitHub issue with the failing case and the result that would
   prove the change. Use a skill or catalog principle for judgment and a
   usage document for steps a person must take.
3. Verify the chosen form. Show a check rejecting the old case and accepting
   the valid one. Walk a human procedure against the actual commands. If a
   stronger defense needs product work, say what remains open and link its issue.
4. In the task report, name the lesson, its durable home, the dated evidence
   and the related issue. If the current test already catches it, cite that
   test. If nothing new merits keeping, give the reason there.

## Tools

Use `rg` to find existing defenses and `gh issue list --state all --search`
to find earlier work. For a catalog change, follow
[Maintaining the engineering knowledge](../../../docs/engineering/maintaining.md).

## Examples

- A second landing overwrote a failure log. The lasting test runs two gates
  and reads the first log after the second. The interim operator step is to
  save the log before the next run. [Issue #1250](https://github.com/Langspan/LangSpan.dev/issues/1250)
- A timing test failed under load. Keep the test name, load and duration.
  Claim a scheduling change helps only after measuring comparable runs.

## Evidence and acceptance

A reviewer can trace the observation to its date and evidence, find the
defense where the next decision happens, and tell which result was verified.

## Continue, stop or escalate

Stop when the existing defense covers the observation. Ask the owner when
the lesson would change a contract or the evidence supports competing decisions.

## Failure modes

- A new rule restates a check that already catches the failure.
- An open issue appears in the report as a shipped fix.
- A single successful run becomes a general performance claim.
