# Orderly completion of native Claude sessions

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The frozen `status-claude-skill-2` phase recorded a successful terminal receipt, complete reported usage and one background start without a terminal notification. The controller reached its deadline. The original capture cannot distinguish a still-running host leader from a descendant holding its stdout pipe open. The phase retains its original completion and acceptance labels. [Frozen phases](phases.jsonl)

## Native Bash controls

Claude Code 2.1.336 ran three native print-mode sessions against a local scripted Messages endpoint. All used the same Bash-only safe-mode settings, a fresh temporary home and a dummy local API key. No paid model calls occurred. The witness was an actual file written by the Bash tool. [Receipt](controls/claude-completion.json)

| Foreground policy | Request | Observed behavior | Native results | Host exit |
|---|---|---|---:|---:|
| Default | Explicit background | Bash wrote the witness. A success receipt preceded the task notification. | 2 | 0 |
| Foreground only | Same explicit background request | The schema omitted the parameter and native validation rejected it. The witness remained absent. | 1 | 0 |
| Foreground only | Ordinary Bash | Bash wrote the witness. No background start appeared. | 1 | 0 |

A prospective Claude runner can set `foreground_only=True` on `native_host.invoke`. This enables `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1`. The paired control qualifies Claude's explicit Bash background feature. Shell code can still create subprocesses. The vendor separately documents scope and exceptions for other tools. [Environment variable reference](https://code.claude.com/docs/en/env-vars)

## Process evidence

The supervisor records the native receipt, observed leader exit, return code, stdout EOF and any group kill separately. It polls the leader while waiting on stdout, drains buffered events and cleans up remaining members of the invocation's process group. A detached writer can still hold the pipe. The supervisor reports that condition promptly and cannot establish termination of processes outside the group. A clean observed exit requires a reaped leader with code zero, stdout EOF and no group kill. Phase completion still depends on validated stream contents.

Six subprocess tests cover queued receipt plus clean exit, nonzero exit, receipt with a live leader at the deadline, early stdout EOF, same-group children with stdout either open or closed, and a detached pipe writer. Each control emits the same synthetic success receipt and meter. The same-group controls also check that a delayed write never materializes after cleanup. The detached control cleans up its known fixture child separately.

Run both controls from the project root on the qualifying macOS host with Claude Code installed.

```sh
python3 -IB benchmarks/skills/history/qualified/test_native_completion.py -v
python3 -IB benchmarks/skills/history/qualified/claude_completion_control.py
```
