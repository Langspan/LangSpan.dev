# A peer's unchanged task line, told again on every status flip (#880)

Observed in one real Claude Code session (2.1.332, claude-opus-5-5) in the
shared checkout on 30 Nov 2026, with about a dozen other sessions at work.
The coordinator was langspan 0.27.0, before this change. Counts come from the
session's own `context_added` events, sequences 403430 to 405943.

| | Value |
|---|---|
| Briefings placed in the session's context | 28 |
| Bytes they added | 34,293 (mean 1,224) |
| Briefings of 1.4 KB or more after the first two | 8 |

Each of those 8 briefings named the same 5 or 6 peers again, each with its
full task line of about 200 bytes. Nothing in those tasks had changed. What
changed was each peer's process check, which flipped between running and
"process no longer confirmed running" as the machine came under load. The task
line was part of the peer's own key, so each flip made the whole line news
twice: once when the check lapsed and once when it came back.

The fix gives the task line a key of its own and keeps that key told while
the peer runs, even through briefings that leave the peer out. A status flip
now names the peer and its status only. The test is
`a_peers_status_change_or_absence_does_not_tell_its_task_again` in
`crates/langspan-core/tests/briefing_changes.rs`. The bytes saved per accepted
task are not yet measured; #872 re-runs the shared-checkout arms for that.
