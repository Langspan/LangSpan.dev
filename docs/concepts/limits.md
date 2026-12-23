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

These four November 2026 [coordination benchmark](../../benchmarks/coordination/README.md)
studies ran Claude Code 2.1.332 with Opus 5.5 on one Mac.

- On 29 November, the [first matrix](../evidence/k1-benchmark/README.md)
  (`efcd8097`, 65 trials) tested two families at two and five sessions.
  Clones with peer task descriptions and LangSpan worktrees each passed all
  20 first builds. LangSpan used about 1.7 times the total tokens.
- On 29 November, the [private-signature study](../evidence/k1-private-decision/README.md)
  (`0c32b413`, 30 trials) used a task where
  only the change itself shows its new form. The combined build passed before
  repair in 5 of 5 LangSpan trials at each of 2 and 5 sessions, and in 0 of 5
  in each clone setup. LangSpan used 28% to 43% more total tokens than
  plain clones, including repair.
- On 29–30 November, the [four-setup study](../evidence/k1-shared-checkout/README.md)
  (`34860451`, 120 trials) also put sessions
  in one checkout, the default, with and without LangSpan, on three families
  at 2 and 5 sessions. The first build passed in 29 of 29 compared plain
  trials and 30 of 30 with LangSpan. One plain trial never made the
  signature change. Including repair, LangSpan used about 1.45
  times the tokens per accepted task. Its holds acted only when two sessions
  edited one file, and each held write was admitted later.
- On 30 November, the [ten-session study](../evidence/k1-shared-checkout-n10/README.md)
  (`7a7a57da`, 60 completed trials and one interrupted attempt) repeated the
  comparison. In one checkout, `private_decision` and
  `discovered_change` passed in 10 of 10 trials with or without LangSpan, and
  LangSpan cost more tokens per accepted task in all three families (327,102
  against 182,492 in `private_decision`).

These studies covered at most ten agents. The
[checkout decision](../adr/0046-shared-checkout-by-default.md) also considers
push contention. A delivered notice establishes receipt. Showing that an agent
changed its approach requires observing what it did next.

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
