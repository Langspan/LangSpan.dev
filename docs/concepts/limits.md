# What LangSpan sees and what it doesn't

**For:** anyone deciding whether LangSpan fits their work, or reading its
claims.
**Covers:** what coordination does and doesn't cover, and what the evidence
shows and doesn't show.

## What coordination covers

- Coordination covers edits that go through the hooks. Writes outside them, and
  edits a host approves after a hold ends, can bypass it. Your agent host's
  permissions and your review still apply.
- Your own editor isn't watched while you type. LangSpan notices the changed
  file afterwards: an agent that read it before is normally stopped once at its
  next edit and told to read it again.
- LangSpan prevents accidents. It doesn't stop an agent that wants to get around
  it.
- LangSpan works on one computer. Agents on two computers don't see each other,
  even in the same repository.
- Interface notices match names. They don't resolve types, so they're advisory.
- A hold doesn't establish that changes in different files are compatible.
- In one folder, one agent's unfinished edit can break another's build.
- If your main branch takes only pull requests, LangSpan can't push to it. After
  your yes it tries once, keeps the finished pieces and names `gh pr create`.
  For such a project, `langspan line off` turns the pushing off, and you open
  your pull requests as before.
- LangSpan is before version 1.0. Commands and settings can still change from
  one release to the next; the [changelog](../../CHANGELOG.md) says what did.
- When one command changes more than 64 files, LangSpan doesn't record which
  lines are whose, so `langspan commit --mine` leaves those files out and lists
  them. The agent is told right after the command.
- LangSpan runs on macOS and Linux (glibc 2.35 or later). The macOS binary isn't
  signed with an Apple Developer ID, so macOS rejects it after a browser
  download. See the
  [install guide](../install.md#a-browser-download-on-macos). You can also
  install it with [Homebrew](../install.md#use-homebrew)
  (`brew install langspan/tap/langspan`) or [npm](../install.md#use-npm)
  (`npm install -g langspan`).

## What hasn't been measured

LangSpan costs tokens, because agents read what their peers did. No current
study compares agents with and without LangSpan. A
delivered notice establishes receipt. Showing that an agent changed its
approach requires observing what it did next.

## What a real host has verified

| Host | Status |
| --- | --- |
| Claude Code | Verified on a real host |
| Codex | Verified on a real host (codex-cli 0.171.0) |
| Grok Build | Edits, refusals and subagents seen in real sessions (Grok Build 1.0.116) |
| Antigravity | Verified on a real host (Antigravity CLI `agy` 1.5.14), except linked worktrees |
