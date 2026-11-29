# Claude Code 2.1.332 shell events

Recorded on 29 November 2026 from a real `claude -p` run of Claude Code
2.1.332 on macOS, in a throwaway repository, by a project hook that copied
each `PostToolUse` and `PostToolUseFailure` event for `Bash` to a file
(issue #83). The model was asked to run `git status --short`, then
`git merge other` on a branch that conflicts.

- `post-bash-status.json`: a command that exited 0 arrives as `PostToolUse`,
  with `tool_response.stdout` and `stderr` and no exit status.
- `post-failure-bash-merge.json`: a command that exited non-zero arrives as
  `PostToolUseFailure`, with `error` holding `Exit code 1`, a newline, and
  the command's output.

Only the transcript path and `cwd` were changed, to `/home/user/...` and
`/work/demo`; everything else is as the host sent it.
