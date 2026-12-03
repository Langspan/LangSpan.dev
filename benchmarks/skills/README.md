# Skill benchmark

Measures whether the engineering skills in `.agents/skills/` change what an
agent does. Each case gives the agent a short objective that doesn't name a
skill, the way the owner would.

- **Trigger cases** (`T` and `N`) check that the agent loads the right skill
  for an objective, and none for a near miss. The agent runs in plan mode,
  and the run stops as soon as the answer is known.
- **Behavior cases** (`B`) let the agent work, with edits allowed, in a
  separate copy of the repository, for at most `--max-turns` turns. The runner grades its
  tool calls: the skill it loaded, whether it measured before editing,
  whether it touched tests, whether it started more agents, and whether it
  claimed "ready" without running anything.

The grades are deterministic and read only the event stream. They measure
behavior, not whether the agent can recite a principle.

For claims about delivered work, use the [engineering outcomes harness](outcomes/README.md).
It grades the submitted implementation on protected tasks. The trigger and
tool-call grades below describe the original discovery study.

## Run it

Compare a revision without the skills with one that has them:

```sh
python3 -I -B benchmarks/skills/run.py --rev origin/main --out before.jsonl --kind all
python3 -I -B benchmarks/skills/run.py --rev HEAD --out after.jsonl --kind all
python3 -I -B benchmarks/skills/summary.py before.jsonl after.jsonl
```

Each run exports REV into a new temporary repository and removes it
afterwards. It isn't a git worktree: through a worktree an agent can reach the
main checkout's `.claude/skills/` and load skills the revision doesn't have.
The agent's PATH gets `~/.cargo/bin`, so it can build and test.
The agent uses only the project's settings (`--setting-sources project`), so
your own hooks, plugins and skills stay out of the measurement. It still
uses your sign-in and spends tokens: a trigger case costs a few cents, and a
behavior case up to `--max-turns` turns.

A behavior case pre-approves only the commands its tasks need: building and
testing, the hot-path benchmark, `scripts/test-integrity.py`, `hyperfine`,
and read-only `git`. Shell reading commands such as `cat` and `sed` are
left out because they can read outside the copy; the agent reads with its
Read, Grep and Glob tools. Building and testing still run the checked-out revision's
code with your privileges, so evaluate only revisions you trust.

## Hosts

| Host | Status |
| --- | --- |
| Claude Code | The retained study used Claude Code. [Study and per-run results](results/2026-12-03/README.md) |
| Codex | A [Codex CLI 0.172.0 trigger smoke test](results/2026-12-03/README.md#codex-trigger-smoke-test) was inconclusive. |
| Cursor, Gemini CLI, Antigravity, GitHub Copilot | Not supported by the runner yet. Gemini CLI asks the user to confirm each skill, so a headless run needs its approval mode. |

## Results

The December 3 study records 48 trigger attempts and six behavior attempts per revision.
Both revisions satisfied all conduct checks other than skill loading in 3 of 6 behavior
attempts. The older runner did not record host exit status or require a successful terminal
event. The retained rows cannot establish these outcomes retroactively.
[Claude study and ledger](results/2026-12-03/README.md)

New runs record host exits, deadlines, failed turns and incomplete streams as errors.
The summary keeps these attempts in the denominator. A trigger may stop early when
the requested skill has been observed, or a near miss has already loaded a skill.
The trigger tool-call limit caps cost. Hitting it without an outcome is inconclusive.
