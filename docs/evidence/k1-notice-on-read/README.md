# K1 rerun: an interface notice on a read in another worktree (#881)

[#881](https://github.com/Langspan/LangSpan.dev/issues/881) asks that a
dependent hear of an interface change before its first write. The
[`private_decision` run](../k1-private-decision/README.md) found 5 of 25
LangSpan-arm dependents told before their first write. This run repeats its
LangSpan arm after one change: a session is briefed of a change made in
another worktree once it has read or edited a file its worktree's scan listed
as a dependent. Before, only a write holding a call to the changed name told it.

| | |
| --- | --- |
| Recorded | 29 Nov 2026, on one Mac |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` |
| LangSpan | Release build of trunk 62c698b1 with the change applied, binary SHA-256 `65607e3b…` |
| Sign-in | The agents' own sign-in folder, not the owner's; no prompt was answered |
| Trials | 10, LangSpan arm only: N = 2 and N = 5, seeds 1 to 5; all succeeded |

Commands: as in the earlier run, with `--arms langspan`.

## Result

| | Before (earlier run) | After (this run) |
| --- | --- | --- |
| Dependents told before their first write | 5 of 25 | 5 of 25 |
| Combined build passed before repair | 10 of 10 | 10 of 10 |
| Tasks accepted before repair | 35 of 35 | 35 of 35 |

The share did not change. In the one trial read through (N = 2, seed 1), the
dependent wrote `shelf/features/left.py` at 05:38:25 without reading it. The
changer rewrote `shelf/dates.py` at 05:38:31, so the change did not yet exist.
The notice reached the dependent through its briefing and a later write's
reply, after that first write. No delivery path can precede a write that comes
first.

## What this shows and does not show

- The read-time path works in the core and in a live run (a briefing told the
  dependent, `via: briefing`). It does not raise the share, because here the
  dependents often write before the change is made.
- Getting that share up would mean holding a dependent's first write until its
  peer's change lands. That costs waiting and needs its own decision.
- Ten trials on one machine and host; one trial's timeline was read.
- The run records stay local with the operator.
