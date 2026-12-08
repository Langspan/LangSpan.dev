# LangSpan

## Branches
Work on `trunk` in the shared checkout. Commit with `langspan commit --mine`; land with `langspan land`. Only `langspan promote` and release PRs target `main`; sync with `langspan ship trunk --sync`.

## Constraints
- One local domain shares one daemon and state dir; distinct worktrees are distinct admission domains.
- Admission is cooperative, not fencing; input digests guard retry identity only; Git observations claim no author or completeness.
- Awareness covers uncommitted/unpushed work without a fixed transport.
- Retain native-host evidence; receipt proves delivery, not changed behavior.
- Never force-push or use `--no-verify`; keep secrets and home paths out of logs and test output.
- No `Claude-Session` trailer or `claude.ai/code/session` URL in public text, issues, comments or reviews.

## Priorities and workflow
Order: correctness, security, integrity, authorization, privacy, supported behavior > independent checks, honest tests, observed evidence > authorized scope and budget. Agent agreement isn't proof or approval.

- Load [routed skills](docs/engineering/catalog.md#routing) before planning; baseline first, freeze criteria, keep failures, record owner contract decisions, scope stretch prompts.
- `roadmap` issues are specs; update ADRs in the same PR; close with `Fixes #N`.
- State assumptions, ask if uncertain, write minimal code, trace each line, keep extractions moves, verify each step.
