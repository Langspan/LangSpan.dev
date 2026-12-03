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

## What the benchmark shows

The [coordination benchmark](../../benchmarks/coordination/README.md) has four
runs, all with Claude Code on one Mac.

- The [first run](../evidence/k1-benchmark/README.md) found that knowing peers'
  tasks was enough for its family, and LangSpan cost more tokens.
- The [second run](../evidence/k1-private-decision/README.md) used a task where
  only the change itself shows its new form. The combined build passed before
  repair in 5 of 5 LangSpan trials at each of 2 and 5 sessions, and in 0 of 5
  without LangSpan. LangSpan used 28% to 43% more tokens than worktrees alone.
- The [third run](../evidence/k1-shared-checkout/README.md) put every session
  in one checkout, the default, with and without LangSpan, on three families
  at 2 and 5 sessions. The combined build passed in every compared trial of
  both, so LangSpan made no difference to it there, and it used about 1.45
  times the tokens per accepted task. Its holds acted only when two sessions
  edited one file, and each held write was admitted later.
- The [fourth run](../evidence/k1-shared-checkout-n10/README.md) repeated the
  third at 10 sessions. In one checkout, `private_decision` and
  `discovered_change` passed in 10 of 10 trials with or without LangSpan, and
  LangSpan cost more tokens per accepted task in all three families (327,102
  against 182,492 in `private_decision`).

No run measures more than 10 agents, so the one-checkout default
([ADR 0046](../adr/0046-shared-checkout-by-default.md)) is measured only up
to 10. A delivered notice
shows receipt, not a change in the agent's approach.

## What a real host has verified

| Host | Status |
| --- | --- |
| Claude Code | Verified on a real host |
| Codex | Verified on a real host (codex-cli 0.171.0) |
| Antigravity | Verified on a real host (Antigravity CLI `agy` 1.5.14), with [two limits](../usage/connect-a-native-agent.md#antigravity) |
| Cursor | CLI verified on cursor-agent 2026.12.01-2cce722; the editor is not yet verified |

[Host evidence and versions](../reference-overview.md#current-availability) list
what each run covered. LangSpan no longer supports Gemini CLI. To remove an
earlier install, see
[the connect guide](../usage/connect-a-native-agent.md#removing-an-earlier-gemini-cli-install).
