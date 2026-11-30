# Desktop notices

**For:** developers who want to know when a session is refused, a check fails
or a handoff waits, while they look at something else.
**Covers:** switching notices on, what raises one, how it is shown and how
often.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)), and `osascript` (macOS)
or `notify-send` on the coordinator's `PATH`.

## Switch notices on

The coordinator can show a desktop notice (roadmap H3). It is off until you
switch it on:

```sh
langspan notify on                 # notices on, sound as it was (off by default)
langspan notify on --sound on      # with a sound
langspan notify status             # on or off, and which notifier was found
langspan notify off
```

`notify on|off` writes `notify` and, with `--sound`, `notify_sound` into
`config.json`, keeping every other setting. The coordinator reads them again
at each notice, so no restart is needed. The limits are set in the same file
(see [Configuration and limits](configuration-and-limits.md#configuration-and-limits)).

## What raises a notice

| Trigger | Detail |
| --- | --- |
| A refusal | Any `write_refused` event: a write held by another session, a stale or unread edit, a held commit. |
| A failed automatic check | See [ADR 0030](../adr/0030-automatic-checks-after-write-batches.md). |
| A waiting handoff | A handoff no session has taken up for 10 minutes. A handoff already waiting when the coordinator starts is timed from that start. |

A notice looks like this:

```text
LangSpan
demo: codex.7c2e9a1b… refused on src/api.rs (held by claude-code.4f1a0c3d…)
```

| The body holds | The body never holds |
| --- | --- |
| The workspace's directory | A prompt |
| The session: its host and the first eight characters of its ID | A message's or handoff's text |
| At most three paths, with a count of the rest | A check's output |
| At most 200 bytes in all | File content |

## How a notice is shown

```mermaid
flowchart LR
    Event["Refusal, failed check<br/>or waiting handoff"] -->|"raises"| Coord["Coordinator"]
    Coord -->|"within the limits"| Thread["Notice thread"]
    Coord -->|"over a limit"| Drop["notice_dropped in the log"]
    Thread -->|"runs, killed after 2 s"| Notifier["osascript or notify-send"]
    Notifier -->|"shows"| Desk["Desktop notice"]
    Thread -->|"logs"| Sent["notice_sent in the log"]
```

*Figure 1. The coordinator hands each notice to a thread of its own, which
runs the first notifier it finds; a notice over a limit is dropped and
logged.*

The notifier is `osascript` on macOS and `notify-send` on other systems, the
first one found on the coordinator's `PATH`. It runs as a child process the
coordinator kills after 2 seconds. It runs on a thread of its own, so no hook
or request waits for it. Nothing about it reaches the model, holds or refuses
anything, or uses the network.

| Sound | `notify-send` | `osascript` |
| --- | --- | --- |
| On | Asks for the `message-new-instant` sound. | Asks for `Glass`. |
| Off | Passes the `suppress-sound` hint, so a desktop set to play a default sound for every notice stays quiet for these. A notification server that ignores the hint may still play one. | Names no sound, which macOS shows silently. |

| Case | Result |
| --- | --- |
| Neither program found | Nothing is shown, and `notify status` says so. It looks on its own `PATH`, which is normally the coordinator's. |
| No desktop session in the coordinator's environment (no `DBUS_SESSION_BUS_ADDRESS`) | `notify-send` fails; the coordinator logs that once and goes on. |

## How often

At most one notice of a kind is shown per 5 minutes, and 10 per hour in
total; the rest are dropped. No event is recorded. The coordinator's log
(stderr) records each notice as `notice_sent` or `notice_dropped` with its
kind and reason. A notifier that is missing, fails or times out is also
logged once per coordinator run.

| `notice_dropped` reason | Cause |
| --- | --- |
| `kind_limit` | A notice of the same kind was shown in the last 5 minutes. |
| `hourly_limit` | 10 notices were shown in the last hour. |
| `queue_full` | The notice thread's queue is full. |
| `notifier_missing` | Neither `osascript` nor `notify-send` was found. |
| `notifier_failed` | The notifier exited with an error. |
| `notifier_timed_out` | The notifier ran longer than 2 seconds and was killed. |

## Check that it worked

Run `langspan notify status`. It says whether notices are on and which
notifier was found.

## Next steps

- [Configuration and limits](configuration-and-limits.md)
- [Coordination policies](coordination-policies.md)
