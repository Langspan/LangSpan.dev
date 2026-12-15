# LangSpan

## Branches
In a shared checkout, commit your lines with `langspan commit --mine -m MESSAGE`. Open the bot pull request with `langspan ship BRANCH COMMIT --pr --title TEXT --body-file FILE --base main`. Reviewed changes enter the squash merge queue.

## Constraints
- One local domain shares one daemon and state dir; each worktree is its own admission domain.
- Admission is cooperative, not fencing; input digests guard retry identity only; Git observations claim no author or completeness.
- Awareness covers uncommitted/unpushed work over any transport.
- Keep native-host evidence; receipt proves delivery, not changed behavior.
- Never force-push or use `--no-verify`; no secrets or home paths in logs or test output.
- No `Claude-Session` trailer or `claude.ai/code/session` URL in public text, issues, comments or reviews.

## Priorities and workflow
Order: correctness, security, integrity, authorization, privacy, supported behavior > independent checks, honest tests, observed evidence > authorized scope and budget. Agent agreement isn't proof or approval.

- Load [routed skills](docs/engineering/catalog.md#routing) before planning; baseline first, freeze criteria, keep failures, record owner contract decisions, scope stretch prompts.
- `roadmap` issues are specs. Update ADRs in the same PR. Use the `Closes-after-green: #N` trailer to close after green main CI, or `Refs #N` for related work.
- [Checks, not approvals](docs/engineering.md#gates).
