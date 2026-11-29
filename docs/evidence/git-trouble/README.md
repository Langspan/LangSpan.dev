# Git trouble on a real host: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of issue #83's change on `trunk`.
Sign-in was the agents' own folder. Issue #83.

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
claude_git_trouble --run-ignored only` ([test](../../../tests/live/claude_git_trouble.rs)).

## Observed

The test makes a throwaway repository whose `main` and `other` change the
same line, starts a real coordinator, and installs LangSpan's project hooks
with `langspan hooks install claude-code --apply`. It runs `claude -p` with
`--permission-mode default` and `--allowedTools "Bash(git merge:*)"`, a rule
for this one command in this repository; no mode that skips prompts is used
and no prompt was answered. The agent ran `git merge other`, which stopped on
its conflict (the file holds `<<<<<<<`), and Claude Code sent LangSpan's hook a
`PostToolUseFailure` whose `error` was `Exit code 1` and Git's output.

The coordinator then held one event of the type, and nothing else from the
command:

```json
{"seq":16,"event":{"type":"git_trouble_observed","session_id":"claude-code.de22905a-6ad9-423a-941a-9032078ee68b","workspace_id":"live","kind":"conflict","verb":"merge","at_ms":2286862122,"generation":1}}
```

The whole event log was searched for `CONFLICT`, `Merge conflict` and the
commit subjects' marker text: none was there. `langspan git-trouble live
--weeks 1 --json` answered:

```json
{"weeks":[{"week":"2026-W48","commits":2,"reverts":0,"conflict_merges":0}],"live":{"conflicts":1,"rejected_pushes":0,"reverts":0,"since_ms":1795937525584},"coverage":{"truncated":false,"timed_out":false}}
```

A first run failed and is kept in the record: the test expected three
commits in `main`'s week, but the third is on `other`, which the merge never
committed. The live count was 1 in that run too; the assertion was corrected
to two commits.

## What this shows, and what it does not

It shows that a real Claude Code merge conflict reaches the installed hook in
the shape the fixtures in `fixtures/claude-code-2.1.332` record, and is
counted once, as a kind and a verb. The rejected push, the revert, and Codex's
shell events are covered by the integration tests in `tests/git_trouble_hook.rs`
with real Git output in recorded event shapes, not by a real-host run here. A
count is a local figure; it is not evidence that LangSpan reduced trouble.
