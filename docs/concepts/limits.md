# Limits and what isn't verified

**For:** anyone deciding whether LangSpan fits their work, or reading its
claims.
**Covers:** what coordination does and doesn't cover, and what the evidence
shows and doesn't show.

## What coordination covers

- Coordination covers edits that go through the hooks. Writes outside them, and
  edits a host approves after a hold ends, can bypass it. Your agent host's
  permissions and your review still apply.
- Interface notices match names. They don't resolve types, so they're advisory.
- A hold doesn't establish that changes in different files are compatible.
- In one checkout, one agent's unfinished edit can break another's build.
- LangSpan runs on macOS and Linux (glibc 2.35 or later). The macOS binary isn't
  signed with an Apple Developer ID, so macOS rejects it after a browser
  download. See the
  [install guide](../install.md#a-browser-download-on-macos). You can also
  install it with [Homebrew](../install.md#use-homebrew)
  (`brew install langspan/tap/langspan`) or [npm](../install.md#use-npm)
  (`npm install -g langspan`).

## What hasn't been measured

LangSpan costs tokens, because agents read what their peers did. No current
study compares agents with and without LangSpan. The studies of November 2026
tested an earlier version and were removed; they are in the Git history. A
delivered notice establishes receipt. Showing that an agent changed its
approach requires observing what it did next.

## What a real host has verified

| Host | Status |
| --- | --- |
| Claude Code | Verified on a real host |
| Codex | Verified on a real host (codex-cli 0.171.0) |
| Antigravity | Verified on a real host (Antigravity CLI `agy` 1.5.14), with [two limits](../usage/connect-a-native-agent.md#antigravity) |

[Host evidence and versions](../reference-overview.md#current-availability) list
what each run covered. LangSpan no longer supports Gemini CLI, Cursor or the
Hermes agent. To remove an earlier install, see the connect guide for
[Gemini CLI](../usage/connect-a-native-agent.md#removing-an-earlier-gemini-cli-install)
or [Cursor and Hermes](../usage/connect-a-native-agent.md#removing-an-earlier-cursor-or-hermes-install).
