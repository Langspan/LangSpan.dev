# LangSpan project context

LangSpan gives teams and their coding agents a shared view of work in progress. The hypothesis: relevant information delivered before the next affected decision reduces avoidable rework and manual relay, while preserving useful parallel work and human review. [The mission](docs/mission.md) owns the direction and the evidence needed to establish that benefit.

## Branches

Work on `trunk` in the shared checkout. Commit your lines with `langspan commit --mine` and land with `langspan land`. Only `langspan promote` and the release pull request target `main`. When `main` moves, run `langspan ship trunk --sync`.

## Before any change

- Follow [engineering practice](docs/engineering.md) and the [engineering standard](docs/engineering-standard.md). Each principle needs enforcement, an acceptance test, or a reason for human judgment.
- Write docs, comments, CLI messages, commits and pull request text to [docs/writing-style.md](docs/writing-style.md). Keep public claims within [docs/positioning.md](docs/positioning.md).

## What to work on

Every capability still to build is a GitHub issue labeled `roadmap` ([the list](https://github.com/Langspan/LangSpan.dev/issues?q=label%3Aroadmap)); the issue is the full specification and names the ADR that decides it. [docs/roadmap.md](docs/roadmap.md) indexes them by area.

- Read the issue and ADR. Pick planned work or a decision whose revisit condition holds.
- Propose any change of decision as an ADR change in the same pull request, and update the issue.
- A pull request that finishes a capability says "Fixes #N"; the index is [generated](docs/development-process.md#generated-files), not edited.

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
- A delivered message or a successful status query shows receipt, not an observable change in approach. The [mission](docs/mission.md#what-success-means) defines the measures.

## Priorities and skills

In order: correctness, security, data integrity, authorization, privacy and supported behavior; then an independent acceptance check before a material change, honest tests and evidence as observed; then the authorized scope and budget. Agreement between agents is not proof or approval.

Load the matching methodology skill from `.agents/skills/` (Claude Code: `.claude/skills/`). [The catalog](docs/engineering/catalog.md) routes objectives to skills, including ship requests: load `engineering-review` and `test-integrity`. Rust and software architecture guidance is optional. Skills apply **Ambitious objectives**, **Hill climbing**, **Empirical verification**, **Adversarial verification**, **Research persistence**, **First-principles investigation** and **Constraint preservation**: baseline first, a check you can't edit, failures kept. Freeze acceptance criteria before implementation. Record the owner’s decision on contract changes. Follow the [verification integrity rules](docs/engineering-standard.md#verification-integrity).


Lauren’s four prompts:

- Make this 100× faster.
- Delete half the codebase without breaking anything.
- Turn every bug we’ve ever fixed into a property test.
- Find all implicit invariants. Formally prove them or find counterexamples.

## Where things are

[Architecture](docs/architecture.md), [implementation status](docs/IMPLEMENTATION_STATUS.md), [usage](docs/usage.md), [development process](docs/development-process.md), [ADRs](docs/adr/0001-local-coordination.md), [threat model](docs/security/threat-model.md), [coordination benchmark](benchmarks/coordination/README.md) and [product overview](README.md).

## How to work

State assumptions and plausible readings. Ask when uncertain.

Use the least code that solves the problem. Avoid speculative options and single-use abstractions.

Trace every changed line to the task. Keep an extraction to moves.

Define success and verify it. For multi-step work, plan a check per step.

**No session links in public text.** Don't put a link to an agent session (a `Claude-Session:` trailer or any `claude.ai/code/session` URL) in commits, pull requests, issues or comments. A `Co-Authored-By:` trailer and a "Generated with Claude Code" line are fine.
