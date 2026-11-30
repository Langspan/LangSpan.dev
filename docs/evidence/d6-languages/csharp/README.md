# C#: an interface change reaches a real Claude Code session

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`. Sign-in was the agents' own
folder. Issue #801, part of #55 (roadmap D6).

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
claude_languages --run-ignored only --no-capture`
([test](../../../../tests/live/claude_languages.rs), `csharp_notice_reaches_a_real_session`).

## Observed

The test makes a throwaway Git repository: `src/Net.cs` defines the method
`Upload` and `src/Cli.cs` calls it (`Net.Upload("x")`). It starts a real
coordinator, adds the workspace, installs LangSpan's project hooks with
`langspan hooks install claude-code --apply`, and waits for the index to hold
the symbol. Both sessions are real `claude -p` runs with `--permission-mode
default`; no mode that skips prompts was used and no prompt was answered.

1. **B reads the caller.** B uses `Read` on `src/Cli.cs` and ends.
2. **A's edit.** A, with `--allowedTools` naming only `Edit(src/Net.cs)`, reads
   `src/Net.cs` and edits the definition: `Upload(string body)` → `Upload(string body, int retries)`. It left `src/Cli.cs`
   alone, as told, and said the call no longer matched.
3. **The delivered notice.** B, resumed with `--resume`, had this in its hook
   context (quoted from the session's stream):

```text
Interface change in "src/Net.cs" (last edited by session claude-code.0a19a2b0-cb6d-4816-9e07-749eb09e671c), 4s ago: method "Upload" changed from "public static int Upload(string body)" to "public static int Upload(string body, int retries)". Your files that mention these names (a name match, not a checked use): "src/Cli.cs"
```

4. **B's next tool action.** `Read` of `src/Cli.cs`. B answered that the file was
   unchanged, that another session had changed `Upload` to take a second
   parameter, and that its call no longer matched. It edited nothing and asked
   which value to pass.

**A failed step, kept.** B's first `Read` in this run used a mistyped path (a `-work` suffix in place of `/work`). The headless session could not ask for it and it was not granted; B read the right path next. The delivery was not affected.

No late or missing delivery was seen in this run: the notice reached B's first
prompt after A's edit.

## What this shows, and what it does not

It shows that the C# definition's changed signature was indexed,
that the notice named the changed definition and the caller file, and that a
real, separate Claude Code session received it and took a next action that
refers to it. It is receipt plus a read, not a reduction in repair: B did not
fix the caller, and one run is not evidence that interface notices reduce
repair or manual relay. The [mission](../../../mission.md#what-success-means)
defines that measure. The mention list is a name match, not a checked use.
