---
name: backlog-refinement
description: Translate a product decision into deduplicated, independently acceptable GitHub work. Use when refining issue drafts, dependency edges or the boundary between an approved change and speculative follow-ups.
---

# Backlog refinement

## Load

Use the [backlog and delivery rules](../../../docs/development-process.md#backlog) and the [issue handoff](../../../docs/factory/idea-to-issue.md). The product decision owns the scope.

## Protect first

Read the source issue, the approved behavior, its non-goals and affected consumers. Preserve the check that would reject a superficially plausible implementation. Keep the owner's open decisions visible.

## Method

Search by symptom and operation across open and closed work. For a match, inspect the issue, PR, acceptance and release separately. Recommend adding evidence to an existing item, reopening, splitting or drafting a new issue. Keep one issue when one change can be released and tested independently. Add children only for distinct outcomes. Specify which dependency unblocks which acceptance check and which siblings can proceed independently.

A mechanical change that reaches the whole codebase, such as renaming a shared type, can't land green as one slice. Sequence it as expand–contract: one issue adds the new form beside the old; migration issues move callers in batches sized by reach (a crate or a directory), each blocked by the expand and green because the old form remains; a last issue, blocked by every batch, removes the old form. When a batch can't be green alone, the batches share a branch and only a final integrate-and-verify issue promises green.

## Tools

Use the repository's feature or defect issue form, MoSCoW labels, WSJF inputs and area limits. Keep score inputs unknown until supported. Apply EXE-003 and REV-005 when defining an executable check and its exact candidate.

## Examples

For onboarding, “configuration written”, “a real hook event arrived” and “MCP answered from the intended coordinator” require different observations. One parent can link separate native evidence when a host is unavailable.

## Evidence and acceptance

Give the next worker the decision and issue references, scope, dependency, intended behavior, adverse case, verifier and release boundary. A reviewer should be able to reject the work using those inputs. Each draft identifies proposed labels and existing matches. Nothing in a draft changes GitHub.

## Continue, stop or escalate

An unresolved policy or product decision goes back to its owner. Once scope and execution are authorized, use existing LangSpan planning, ownership, review and landing.

## Failure modes

Opening a fresh issue when a release already includes the capability. Splitting one mutually dependent change into several apparently ready items. Turning unknown cost or value inputs into a precise priority score.
