# Anchored notes in a briefing: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 (arm64), LangSpan debug build of
the `trunk` branch, Claude Code 2.1.332 run headless (`claude -p`). Hooks were
installed with `langspan hooks install claude-code --apply` in a temporary Git
repository with its own coordinator. Paths are rewritten to `/work/e1`;
nothing else is edited. Part of #278.

The repository held `src_api.rs` with `parse_upload` and `other`. The note was
recorded with `langspan remember e1 "parse_upload must reject empty paths and
never touch the network." src_api.rs --symbol parse_upload --tag api`. The
steps are in [host-runs.json](host-runs.json); the coordinator's event log is
in [langspan-events.json](langspan-events.json).

## Claude Code: observed

| Run | State of the note | What the session was asked | Result |
| --- | --- | --- | --- |
| 1 | `current` | Quote any note text in its context, with no tool use and no file read | `NONE`. The session was not working on the note's file, so the note was not told. |
| 2 | `current` | Read `src_api.rs`, then quote what a LangSpan hook said about a note | The model quoted: `Remembered for this repository (about parse_upload in "src_api.rs") [api]: "parse_upload must reject empty paths and never touch the network."` |
| 3 | `changed` | The same prompt, after `parse_upload`'s body was edited | The model quoted: `Remembered for this repository (about parse_upload in "src_api.rs"; the code changed since this note was written) [api]: ...` |

Between runs 2 and 3 the definition changed on disk; the log holds one
`note_anchor_changed` event and `recap` then read `anchor_state: changed`.

So a real Claude Code session received an anchored note in its model context
once it worked on the definition's file, and a note whose code had changed was
reported as changed. Run 1 shows the note is not told to a session that has
touched nothing it is about.

## Not established

- **Codex.** `codex-cli 0.172.0` is installed. Its project hooks run only
  after the owner reviews and trusts them in Codex's own interactive review,
  per path. That review was not done, and trust was not written into Codex's
  configuration by hand, so no Codex hook fired and no Codex run is recorded.
  This part of #278 remains open.
- **Other states.** `gone` and `unknown` were not run on a host.
- **A changed approach.** The runs show receipt. They do not show the model
  acting differently because of the note.
- **Sample size.** One session per state, one repository, one host.
