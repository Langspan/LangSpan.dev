# Decide what belongs on the backlog

**Intake.** Retain the original words privately. Record the source and observation date, affected audience, user task, alternatives, urgency, authority and unknowns. Say whether the source is an owner observation, customer report, competitive claim, paper, reproduced defect or hypothesis. For a paper, inspect the original population, comparator and limitations before generalizing. One observed episode can justify investigating without establishing prevalence.

**Recover existing work.** Read the mission, positioning, implementation evidence, governing ADR and both repositories' relevant guides. Search the operation, symptom and vocabulary for the current alternative. Include closed and abandoned work. For example:

```sh
gh issue list -R Langspan/LangSpan.dev --state all --search 'dashboard in:title' --limit 100 --json number,title,state,url
gh pr list -R Langspan/LangSpan.dev --state all --search 'dashboard' --limit 100 --json number,title,state,url
gh issue view 1052 -R Langspan/LangSpan.dev --json stateReason,body,comments
```

Record the search date, queries, important matches and limits. Read actual close reasons and released behavior. If the tracker is unavailable, draft locally with duplicate status unknown. Recheck before an authorized write.

**Decision.** Give the owner a brief they can act on:

| Field | What to record |
| --- | --- |
| Opportunity and evidence | Who struggles with which job, concrete episode, source, competing interpretation and missing observations |
| Options | Current alternative, smallest experiment and proposed investment; value, effort, reversibility and risks of each |
| Recommendation | Reject with reason/revisit condition, discover further, experiment, refine existing work or approve new work |
| Authority | Proposed or decided, named owner, decision reference, date, scope, budget and explicit exclusions |
| Test | Baseline, outcome and denominator, independent acceptance, threshold to stop or reverse, and how to learn if the work causes harm |

A small defect can collapse the brief to its symptom, reproducer and acceptance. For a new interface, walk the journey, compare at least two meaningful approaches where unresolved, prototype only the uncertain part and test keyboard/accessibility, interruption and recovery. Say when validation is still pending. Use the ADR process for an expensive-to-reverse choice.

**Issue preparation.** Start with the [feature](../../.github/ISSUE_TEMPLATE/feature.yml) or [bug](../../.github/ISSUE_TEMPLATE/bug.yml) form. For a capability draft include the following:

```text
Title — user-visible outcome
Situation and current alternative —
Decision, source and governing ADR —
Existing issue or reason for a new one —
Index — one sentence for the generated roadmap
Scope and non-goals —
Acceptance — successful case, adverse case, independently owned check
Dependencies / blocks — issue or local draft identity and what it supplies
Owner, proposed area, type, MoSCoW and size —
WSJF inputs — value, time criticality, risk reduction, job size; unknowns and rationale
Release and outcome evidence — destination, observation window and owner
```

For bugs, include version, installation, host/platform, expected/observed behavior and a minimal reproducer. Use the private reporting route for suspected vulnerabilities. Follow the [actual value policy](../development-process.md#value-first-delivery). WSJF uses (value + time criticality + risk reduction) / size; the documented tie-break uses priority labels. Surface a conflicting owner priority for resolution. Never choose inputs to manufacture a rank. Generated roadmaps come from approved GitHub issues.

For linked children show a deliverable, blocker and check per child. Keep coupled slices under one owner. Present the proposed GitHub writes together, including whether to amend existing work. Publish only with authority for that repository and operation. Record returned issue URLs before retrying a partial batch and search again to prevent duplicate children.

## From approved work to release

1. Find the ready, independently checkable slice. Respect the [work-in-progress and debt limits](../development-process.md#work-in-progress) and current integration health. Keep shared API and dependent changes in sequence until their checks can run independently.
2. In the team's actual LangSpan domain, read a brief and declare intent against the correct workspace. Check paths, affected consumers and the outstanding assumptions. Give workers the issue, boundary and verifier. No pool of permanent role agents is required.
3. Preserve the baseline before editing. Run affected tests and register the real verification command with `langspan check run`. Inspect `langspan check status` on the candidate. Retain source identity, counts, failures, gaps and unresolved review findings. A test tied to a different tree needs re-evaluation.
4. Use the [integration and release policy](../development-process.md#integration). Respect stops on red, queue limits and required reviews. Capture original landing and promotion identifiers. For a squash, check the reviewed combined tree against the promoted tree and follow the promoted commit into the published tag. An unmatched SHA stays unexplained until traced.
5. Hand the verified release and remaining gaps to the [marketing workflow](release-to-market.md). Use the [scorecard](scorecard.md) to revisit the original product decision. Reopen a failed assumption or file a scoped regression when authorized.
