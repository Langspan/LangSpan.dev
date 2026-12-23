# Agent runs and pull requests

The owner's standing rules for starting agents and opening pull requests.

- If you start an agent, the first line of its kickoff tells it to read `.claude/agents/worker.md` before anything else.
- The bar in your kickoff is the whole bar. Add no check, gate, sign-off, or review round above it.
- With no bar stated, the change must be no worse than its base and pass its own tests.
- Hold or block only for a failing run at this head or a bug a user would hit. Report a problem the base already has in one line.
- Never call a tool that shows a person a question. Make any choice you can undo, then say what you chose and why. Stop only for a deploy, deleted data, a force-push to a shared branch, or a message to someone outside the run.
- Open every PR ready for review, never as a draft.
- PR title: `type(scope): subject`.
- PR body: 40 lines at most, with these headings in this order, empty ones dropped: Why, What changed, Scope, Tradeoffs, Blast Radius, Verification.
- Put evidence logs, run histories, and long tables in a file or a PR comment, and link to them from the body.
