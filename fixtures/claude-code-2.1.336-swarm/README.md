# Claude Code 2.1.336 events for a swarm member

Recorded on 4 December 2026 from Claude Code 2.1.336 on macOS, in a
throwaway repository, for the waiting states of
[ADR 0063](../../docs/adr/0063-start-a-crew-from-langspan.md). Claude ran
interactively in a private tmux server, with `--permission-mode default`,
`--setting-sources project` and a `--settings` file. Keys were sent with
`tmux send-keys`. Each hook copied its event to a file.

The project settings file had SessionStart, UserPromptSubmit,
PostToolBatch, Stop and SessionEnd hooks. The `--settings` file added
Notification, Stop, PermissionRequest and PreToolUse with matcher
`AskUserQuestion`. Both Stop hooks ran for each reply, so hooks from
`--settings` add to the installed ones.

- `session-start.json`, `user-prompt-submit.json`: the session starts and
  is asked to run `touch b.txt`.
- `notification-permission-prompt.json`: the permission dialog for that
  command. `notification_type` is `permission_prompt`.
- `post-tool-batch.json`, `stop.json`: the command ran after the dialog was
  answered, and the reply ended.
- `pre-tool-use-ask-user-question.json`: asked to use AskUserQuestion, the
  model called it.
- `notification-after-ask-user-question.json`: that question's dialog also
  sends a Notification of type `permission_prompt`, not
  `elicitation_dialog`.
- `notification-idle-prompt.json`: within 100 s of a finished reply, type
  `idle_prompt`.
- `session-end.json`: `/exit`.
- `permission-request-bash.json`, `permission-request-ask-user-question.json`:
  from two later sessions of the same run, with PermissionRequest added. It
  names the tool and arrived within 0.3 s before the pane, polled every
  0.25 s, showed the dialog, for both a shell command and a question. The Notification for the same
  dialog arrived about 6 s after it, both times.

Not recorded: an `elicitation_dialog` Notification, which needs an MCP
server that asks for input. In `claude -p`, no Notification, PermissionRequest or
AskUserQuestion event came: a command that needed permission was refused
without a dialog, and the model found no AskUserQuestion tool.

The folder trust dialog showed before any hook ran, so a pane on that
screen has not joined.

Only `cwd`, `transcript_path`, `scratchpad_dir` and the directory in
`permission_suggestions` were changed, to `/work/demo` and `/home/user/...`;
everything else is as the host sent it.
