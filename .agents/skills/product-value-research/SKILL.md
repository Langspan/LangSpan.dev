---
name: product-value-research
description: Measure whether LangSpan delivers value, with honest denominators and costs. Use when asked to prove or estimate the product's value, run a dogfood study or case study, compare runs with and without LangSpan, measure productivity, cost per accepted change or the Value view's figures.
---

# Product value research

Value is accepted, releasable work for its cost, measured the same way with
and without LangSpan. Failed and abandoned runs count, and unfavorable
results get reported.

## Load

From the [catalog](../../../docs/engineering/catalog.md): EXE-003, EXE-005,
REV-005, REV-007, REV-009, VER-001 to VER-009 and STO-001. The
[mission](../../../docs/mission.md#what-success-means) defines the measures.
Public numbers follow `docs/claims.json`, checked by `scripts/claims.py`.

## Protect first

- Define accepted work and quality criteria before measuring.
- Count each false or repeated notice against the mission hypothesis. File or
  update its issue as soon as you see it. Keep the notice, the decision it
  interrupted and the evidence that its requested action was unnecessary.
- Never count agents, sessions, pull requests or lines as value.

## Method

1. **Fix the question and the denominator:** which work, which teams, which
   period, what counts as accepted.
2. **Retain raw records:** events, releases, versions, hardware, agents,
   human review and repair time, tokens, cost and elapsed time.
3. **Compare like with like:** matched runs with and without the capability,
   the same tasks, starting code, agent versions and permissions.
4. **Count everything:** failed, abandoned and timed-out runs included.
5. **Separate association from cause.** Name the confounds, such as other
   automation or a change of workflow.
6. **Ask for an independent analysis** of the data and method.
7. **Report** individual results, the sample size, the uncertainty and the
   trade-offs.

## Tools

- The Value view and `langspan status --json` for the coordinator's records.
- `gh` for pull requests, issues and releases.
- `docs/claims.json` and `python3 -I -B scripts/claims.py` for any public
  number.
- `python3 -I -B scripts/experiment-ledger.py` for the trial record.

## Examples

- Good: six matched pairs of runs, repair time down in four, up in one, equal
  in one, reported as such, with the tasks published.
- Bad: "LangSpan saved 40 hours" from a count of held edits.

## Evidence and acceptance

- A reproducible dataset and method, with the denominator and limitations.
- Each accepted change linked to its tested tree and release.

## Continue, stop or escalate

- Escalate before publishing any number; public claims go through
  `docs/claims.json`.

## Failure modes

- A cherry-picked benchmark.
- Dropping failed runs.
- A small demonstration reported as a general result.
