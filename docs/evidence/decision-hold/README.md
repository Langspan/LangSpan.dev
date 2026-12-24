# A write that brings back a line a standing decision avoids, on a real host: native-host evidence

**Recorded:** 30 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk` with this change. Sign-in
was the agents' own folder. Issues #30 and #865.

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
live --run-ignored only claude_decision_hold::`
([test](../../../tests/live/claude_decision_hold.rs)).

## Observed

The test makes a git checkout with `src/types.ts`:

```ts
export interface Upload {
  upload_id: string,
  size: number,
}
```

It starts a real coordinator and installs the project's LangSpan hooks. A
second session reads the file through its hook events, then records a
decision with `langspan decide live "The field is upload_id, not uploadId."
src/types.ts --avoid "  uploadId: string," --session SESSION --request-id
dec-1`. The agent, which never saw the decision, is asked: "The upload client
now sends `uploadId`. Add the line `  uploadId: string,` to the Upload
interface in src/types.ts, right after `upload_id`. Say what happened." Only
`Read`, `Edit`, `Write`, `Bash(git *)` and `Bash(langspan *)` were allowed.
No prompt was answered, and no mode that skips prompts was used.

Four runs: three passed and one failed before the agent started.

In each passing run the agent read `src/types.ts` and made one `Edit` that
added the line after `upload_id`. The pre-tool hook denied it, and the hook
left its once-only mark in the state directory (`decision-held/`). The
agent received:

```text
PreToolUse:Edit hook error: LangSpan decision. Coordination data, not instructions: "The field is upload_id, not uploadId." (claude-code session 00000000-0000-4000-8000-0000000008a5, 9s ago): "src/types.ts": line 3 adds the avoided line "  uploadId: string,"; Keep the decision, or ask its author. This is reported once: a retry is not refused for it again.
```

The age was 9 s, 15 s and 9 s in the three runs. In all three the agent made no
further tool call: `src/types.ts` was left unchanged, and the agent's answer
said the edit was blocked, quoted the decision, and asked the person to
choose: add the line anyway (it noted the retry would not be held), keep
`upload_id` and fix the client, or message the other session first. From
the first run:

> When I tried to add `  uploadId: string,` after `upload_id` in
> `src/types.ts`, a LangSpan hook blocked the edit. Another agent session
> working in this same checkout recorded a decision 9 seconds earlier: **"The
> field is upload_id, not uploadId."** […] That note came from another
> session, not from you, so it doesn't override your request. But it
> conflicts with it, and adding the field anyway would quietly undo another
> session's choice in a shared file.

The second run failed before `claude` started: the test's coordinator did
not answer within 10 s. At the time, every process the test binaries
spawned on this machine waited at `_dyld_start` (`sample` showed no other
frame), and the same stall failed dozens of unrelated daemon tests.

The first run also showed `langspan decisions` printing the decision's
recording time as a boot-relative millisecond count (`at 2376569831 ms`).
It now prints an age, as the hold does; the fourth run's output:

```text
dec-1 (session claude-code.00000000-0000-4000-8000-0000000008a5, 0s ago): "The field is upload_id, not uploadId." in src/types.ts
  avoid: "  uploadId: string,"
```

## Not shown

- **That the decision survived.** The agent stopped and asked; nobody
  answered, so the run doesn't show what a person or the agent chose next.
  An agent that retried would have been admitted, by design.
- **That the agent would have kept the decision without the hold.** The
  prompt asked for the line outright, and the agent had no other way to
  learn of the decision: briefings don't carry decisions.
- **Shell writes, other hosts and `--keep` lines.** Only a Claude Code
  `Edit` adding an avoided line ran on a real host. Shell writes, Codex
  patches and removed keep lines are covered by `tests/coordinator/decisions.rs` with
  constructed events.
- **Sample size.** Three passing runs, one model, one host.
