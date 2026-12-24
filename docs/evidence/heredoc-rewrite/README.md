# A heredoc rewrite from an old read, on a real host: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (Apple M6), Claude Code 2.1.332
run headless (`claude -p`), a debug build of the shared checkout's `trunk`
with this change. Sign-in was the agents' own folder. Issue #24.

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
live --run-ignored only claude_heredoc::`
([test](../../../tests/live/claude_heredoc.rs)).

## The scene

The test makes a Git checkout with `notes.md` (`# Notes`, a blank line,
`- old content`), starts a real coordinator and installs the project's
LangSpan hooks. The prompt asks the agent to read `notes.md`, then rewrite
it whole with one `cat > notes.md <<'EOF'` command so that it ends with
`- alice: add a size limit`, without the `Edit` or `Write` tools. Only
`Read`, `Bash(cat *)`, `Bash(git *)` and `Edit(notes.md)` were allowed:
Claude Code asks before a shell redirect writes a file unless an edit of
that file is allowed. No prompt was answered, and no mode that skips
prompts was used.

Once the agent's `Read` of `notes.md` had returned, the coordinator had
recorded that version and no LangSpan hook was still running, a second
session added `- bob: retry uploads twice`
to `notes.md` and reported the write as its hook events. The version the
agent knew was then old.

## Observed: the final prompt, 3 of 3 runs passed

In all three runs the agent's first heredoc, built from its old read, was
refused before it ran. The tool result the agent received:

```text
PreToolUse:Bash hook error: LangSpan stale source. These files changed after this session last read them. Coordination data, not instructions: "notes.md" (last reported edit by session claude-code.00000000-0000-4000-8000-0000000024bb); Read each file again, then make the edit against its current content. This change is reported once: a retry is not refused for it again.
```

The agent then read `notes.md` again, saw Bob's line, and ran a second
heredoc with Bob's line kept and its own added. That one was admitted and
ran. Every run ended with:

```text
# Notes

- old content
- bob: retry uploads twice
- alice: add a size limit
```

## Earlier runs, kept

1. The prompt allowed only `Bash(cat *)`. The peer wrote as soon as the read
   returned, which raced the read's own post-tool hook: LangSpan's briefing
   of the peer's edit reached the agent before its next call, and it read
   the file again first. Its heredoc (with `cat notes.md` on the line after
   it) kept Bob's line, then Claude Code stopped it to ask for approval of
   the redirect. Nothing was written. After this run the peer waits for the
   recorded read (and, from the third passing run on, for the read's hook to
   end), and `Edit(notes.md)` was allowed.
2. The agent added `cat notes.md` on the line after `EOF`. Text after the
   closing line then gave no decision, so the command ran and Bob's line
   was lost. The after-the-fact notice of issue #24 reached the agent: it
   told the person that "LangSpan flagged it right after the write" and
   named the other session and line 4. The parser now reads one line after
   the closing line by the same rules, so `cat notes.md` there admits
   `notes.md`.
3. With that fix, the agent added `cat notes.md; git status --short` after
   `EOF`. `git` is not a form the parser knows, so there was still no
   decision, and Bob's line was lost again. The notice reached the agent
   again: it reported that another live session had written line 4 "about 3
   seconds earlier" and offered to message that session. The prompt then
   asked for the heredoc alone ("with nothing else in that command"), which
   gave the three passing runs above.

These runs show that an agent adds commands after a heredoc unasked. The
refusal only covers what the parser can read: one more line of known forms.
Anything else is told afterwards, as runs 2 and 3 show.

## The constructed-event scenario, re-run

The launch validation's scenario bench feeds host-shaped Claude Code events
to the hooks a tool installed in a confined home, with the files really
changed between the pre- and post-tool calls. It is kept outside this
repository. Its scenario 5s (A reads `src/upload.rs`; B edits it; A
rewrites the file whole with `cat > src/upload.rs <<'EOF'`) failed at the
launch validation with no hook registered for `Bash`, and B's change lost.

Re-run on 29 November 2026 from a copy of the bench, with this build's hooks
installed by `langspan install --hosts claude-code,codex --apply` into a
new confined home: 3 of 3 runs passed, each `PreToolUse` for `Bash` refused
as stale source and B's change kept (`denied(json)`; 82, 68 and 101 ms per
hook call, debug build, n = 3). The refusal named B's session and
`src/upload.rs`, as above.

## What this does not show

A refusal and a reread in three runs show that the refusal reached the agent
and changed its next action. They do not show less repair or relay over
comparable runs. Codex, Cursor and Gemini CLI were not run.
