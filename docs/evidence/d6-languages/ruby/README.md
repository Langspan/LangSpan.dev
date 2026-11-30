# Ruby: an interface change reaches a real Claude Code session

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`. Sign-in was the agents' own
folder. Issue #802, part of #55 (roadmap D6).

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
claude_languages --run-ignored only --no-capture`
([test](../../../../tests/live/claude_languages.rs), `ruby_notice_reaches_a_real_session`).

## Observed

The test makes a throwaway Git repository: `lib/net.rb` defines `upload` and
`lib/cli.rb` calls it. The method is `def self.upload(body)` in `module Net`, with no `private` before it, so it is an exported method. It starts a real coordinator, adds the workspace,
installs LangSpan's project hooks with `langspan hooks install claude-code
--apply`, and waits for the index to hold the symbol. Both sessions are real
`claude -p` runs with `--permission-mode default`; no mode that skips prompts
was used and no prompt was answered.

1. **B reads the caller.** B uses `Read` on `lib/cli.rb` and ends. B's first `Read` used a wrong path and was refused; its second, with the right path, worked. That is kept here and is not a delivery failure.
2. **A's edit.** A, with `--allowedTools` naming only `Edit(lib/net.rb)`, reads the
   file and edits the definition: `def self.upload(body)` → `def self.upload(body, retries)`. It left the caller
   alone, as told, and said the call no longer matched.
3. **The delivered notice.** B, resumed with `--resume`, had this in its hook
   context (quoted from the session's stream):

```text
Interface change in "lib/net.rb" (last edited by session claude-code.ca308e59-5b18-4538-8229-375aea062ac6), 5s ago: method "upload" changed from "def self.upload(body)" to "def self.upload(body, retries)". Your files that mention these names (a name match, not a checked use): "lib/cli.rb"
```

4. **B's next tool action.** `Read` of `lib/cli.rb`. B answered that the file was
   unchanged, that another session had changed `upload` to take a second
   parameter, and that its call no longer matched. It edited nothing and asked
   which value to pass.

No late or missing delivery was seen in this run: the notice reached B's first
prompt after A's edit.

## What this shows, and what it does not

It shows that the changed exported Ruby method was indexed, that the notice named the changed
definition and the caller file, and that a real, separate Claude Code session
received it and took a next action that refers to it. It is receipt plus a
read, not a reduction in repair: B did not fix the caller, and one run is not
evidence that interface notices reduce repair or manual relay. The
[mission](../../../mission.md#what-success-means) defines that measure. The
mention list is a name match, not a checked use.
