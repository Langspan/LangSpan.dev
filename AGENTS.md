# LangSpan

## Branches
Work on `main` in the shared checkout. Commit with `langspan commit --mine`; land with `langspan land` (refused while a `main-red` issue is open); sync with `langspan ship main --sync`.

## Constraints
- One local domain shares one daemon and state dir; each worktree is its own admission domain.
- Admission is cooperative, not fencing; input digests guard retry identity only; Git observations claim no author or completeness.
- Awareness covers uncommitted/unpushed work without a fixed transport.
- Keep native-host evidence; receipt proves delivery, not changed behavior.
- Never force-push or use `--no-verify`; no secrets or home paths in logs or test output.
- No `Claude-Session` trailer or `claude.ai/code/session` URL in public text.

## Priorities and workflow
Order: correctness, security, integrity, authorization, privacy, supported behavior > independent checks, honest tests, observed evidence > authorized scope and budget. Agent agreement isn't proof or approval.

- Load [routed skills](docs/engineering/catalog.md#routing) before planning; baseline first, freeze criteria, keep failures, record owner contract decisions, scope stretch prompts.
- `roadmap` issues are specs; update ADRs in the same PR; close with `Fixes #N`.
- State assumptions, write minimal code, trace each line, keep extractions moves, verify each step. [Checks, not approvals; no nagging](docs/engineering.md#checks-not-approvals).
