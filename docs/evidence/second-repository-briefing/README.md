# Briefing on first work in a second repository: Claude Code run

**Recorded:** 28 November 2026, macOS arm64. Claude Code 2.1.332 and LangSpan 0.15.1 (debug build of trunk), real model, the agents' own sign-in. Paths are rewritten to `/work`.
**Scope:** one Claude Code session moving from repository A into repository B while Claude Code peers read in B. This is issue #19's real-host run **without the Codex peer** that its Evidence line names, so it shows part of the acceptance and the issue stays open.

## Setup

Two throwaway Git repositories, `service-a` and `service-b`, and one coordinator with a fresh state directory. `langspan install --home <tmp> --hosts claude-code --apply` wrote the user-level hooks to a temporary settings file, which each `claude -p` run loaded with `--settings`; the sign-in folder's own settings were not changed. Nothing was auto-approved: the runs only read files, and `--add-dir` named repository B.

## What happened

1. Three headless sessions read `src/lib.rs` in B (two finished, one was still running 25 reads).
2. A session started with `cwd` in A and read `service-b/src/lib.rs` by absolute path. Its tool result carried "First work in service-b in this session." followed by the three peers in B, with the running one's task and file. The agent quoted it ([host-run.json](host-run.json)).
3. `langspan status` listed `claude-code.9429c510-….w3c295194` in B's workspace with `claude-code.9429c510-…` (A) as its `parent`. No `session_conflict` was raised.

A first attempt, with no peer still running in B, produced no briefing: the agent answered NONE. Finished headless sessions do not count as peers there.

## Not shown by this run

- A Codex peer in B (no Codex run was made).
- The second event carrying no repeat, the absolute-path `Edit` and the end of both sessions: covered by `a_session_reaching_a_second_repository_is_briefed_there_once_as_its_own_session` in `tests/user_install.rs`, not re-run on the host.
