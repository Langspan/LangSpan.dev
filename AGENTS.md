# LangSpan project context

LangSpan gives teams and their coding agents a shared view of work in progress. [The mission](docs/mission.md) owns the direction and the evidence needed to establish its benefit.

## Branches

Work on `trunk` in the shared checkout. Commit your lines with `langspan commit --mine` and land with `langspan land`. Only `langspan promote` and the release pull request target `main`. When `main` moves, run `langspan ship trunk --sync`.

## Before any change

- Follow [engineering practice](docs/engineering.md) and the [engineering standard](docs/engineering-standard.md).
- Never force-push or skip hooks with `--no-verify`, and keep secrets, tokens and personal paths out of logs, fixtures and test output; Claude Code's deny list doesn't bind other agents.
- Write docs, comments, CLI messages, commits and pull request text to [docs/writing-style.md](docs/writing-style.md). Keep public claims within [docs/positioning.md](docs/positioning.md).

## What to work on

Each capability still to build is a GitHub issue labeled `roadmap`; the issue is the full specification and names the ADR that decides it. Pick planned work or a decision whose revisit condition holds. Propose any change of decision as an ADR change in the same pull request, and update the issue. A pull request that finishes a capability says "Fixes #N".

## Constraints the code doesn't show

- All participants in one local coordination domain use the same daemon and state directory.
- Admission is cooperative, not filesystem fencing. Writes outside the hooks can bypass it.
- Tool-input digests protect retry identity; they don't validate the source version an agent previously read.
- Git observations identify file-content and branch-head changes without claiming an author or a complete logical change record.
- Liveness never extends or releases a lease.
- Distinct worktrees remain distinct physical admission domains.
- Awareness must include uncommitted and unpushed local work; this doesn't prescribe a shared transport.

## Evidence

- Retain native-host evidence. Parser fixtures and manual CLI calls establish narrower results.
- A delivered message or a successful status query shows receipt, not an observable change in approach.

## Priorities and skills

In order: correctness, security, data integrity, authorization, privacy and supported behavior; then an independent acceptance check before a material change, honest tests and evidence as observed; then the authorized scope and budget. Agreement between agents is not proof or approval.

Load the skill [the catalog's routing](docs/engineering/catalog.md#routing) names before planning, with the Skill tool where the host has one, even if the user didn’t name it. Take a baseline first, check against something you can't edit, and keep failures. Freeze acceptance criteria before implementation. Record the owner’s decision on contract changes. Use the four stretch prompts in the engineering standard only for scoped, authorized objectives.

## Where things are

[Architecture](docs/architecture.md), [implementation status](docs/IMPLEMENTATION_STATUS.md), [development process](docs/development-process.md), [ADRs](docs/adr/0001-local-coordination.md) and [threat model](docs/security/threat-model.md).

## How to work

State assumptions and plausible readings. Ask when uncertain.

Use the least code that solves the problem. Avoid speculative options and single-use abstractions.

Trace every changed line to the task. Keep an extraction to moves.

Define success and verify it. For multi-step work, plan a check per step.

**No agent session links in issue bodies, comments or review text.** No check sees those surfaces; `scripts/content-check.py` covers the tree, landed commits and pull request titles and bodies.
