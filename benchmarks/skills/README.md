# Engineering skill evaluation

Use the [engineering outcomes harness](outcomes/README.md) to evaluate whether guidance
changes the work an agent delivers. It scores the exact submitted files against
protected acceptance criteria. The [evaluation protocol](outcomes/protocol.md)
defines each comparison and how to report costs, missing observations and failed trials.

The [historical native corpus](history/README.md) keeps the results of trials on the real Rust
repository.

Use the discovery benchmark below to check whether the host routes an objective
to the appropriate skill. A trigger case stops once the expected skill appears.
The original behavior cases also record tool-call patterns. The [grader audit](outcomes/audit.md)
reproduces cases where those patterns passed despite a missing baseline or stale
verification. Keep those historical grades separate from accepted-work measurements.

## Reproduce the original routing and conduct study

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
testing, the hot-path benchmark, `gate-checks test-integrity`, `hyperfine`,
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

On 4 December 2026, Claude Code 2.1.337 ran trigger case T25 once per
revision. On `origin/main` (`9927ef9d`) it loaded regression-elimination.
On `30b1d358` it loaded compounding, at which point the runner stopped.
This pair measures discovery only. [T25 run records](results/2026-12-04/compounding.jsonl)

The December 3 study records 48 trigger attempts and six behavior attempts per revision.
Both revisions satisfied all conduct checks other than skill loading in 3 of 6 behavior
attempts. The older runner did not record host exit status or require a successful terminal
event. The retained rows cannot establish these outcomes retroactively.
[Claude study and ledger](results/2026-12-03/README.md)

New runs record host exits, deadlines, failed turns and incomplete streams as errors.
The summary keeps these attempts in the denominator. A trigger may stop early when
the requested skill has been observed, or a near miss has already loaded a skill.
The trigger tool-call limit caps cost. Hitting it without an outcome is inconclusive.
