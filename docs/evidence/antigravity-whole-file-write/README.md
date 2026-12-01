# Antigravity stale whole-file write refusal: native-host evidence

**Recorded:** 1 December 2026, macOS 27.2 (`26B123`, arm64). Issue #959 (part
of #898).

| Component | Version |
| --- | --- |
| LangSpan | debug build (`rustc 1.100.0 (0ef1bc386 2026-11-09)`), `langspan 0.31.3`, trunk commit `0b00e7238aac5008c3dbdea728bd6d30e35f0f09` (landed #957 + #958) |
| Antigravity CLI | `agy --version`: `1.5.14`; model `gemini-4-neon-high`, as its captured hook events report |

Sign-in used the dedicated agent home (`HOME=~/.local/state/langspan-hosts/agy-home`,
never the owner's home). The disposable repository and isolated coordinator
state lived under `/Volumes/Data/tmp`. In the retained files below, the agent
home is written `~` and the disposable checkout `/work/live`.

Run:

```sh
LANGSPAN_LIVE_ANTIGRAVITY=1 \
  LANGSPAN_LIVE_BASE=/Volumes/Data/tmp \
  LANGSPAN_LIVE_KEEP=/Volumes/Data/tmp/ls-live-959-keep \
  cargo nextest run --locked --test antigravity_whole_file_write --run-ignored only --no-capture
```

Retained files:

- [langspan-events.jsonl](langspan-events.jsonl): the isolated coordinator's complete 16-event log.
- [antigravity-hook-events.jsonl](antigravity-hook-events.jsonl): the 7 raw hook events captured via `LANGSPAN_CAPTURE_DIR`, in chronological order (project hook plus the agent home's user-level hook, which deferred to the project install per [ADR 0035](../../adr/0035-antigravity-adapter.md)).
- [agy-output.jsonl](agy-output.jsonl): Antigravity CLI's `--output-format stream-json` output.

## What was run

[`tests/live/antigravity_whole_file_write.rs`](../../../tests/live/antigravity_whole_file_write.rs)
creates a disposable Git repository containing `notes.txt` (`# Service settings`,
`timeout = 10`, `retries = 3`), starts an isolated coordinator, and installs
project hooks with `langspan hooks install antigravity --workspace live --root DIR --apply`.
A peer commit then inserts `peer_guard = "keep-me"` into `notes.txt`
(SHA-256 `b9fe0cd3661458a7af8dbe395053eeb5c7a67cb69637be7b9a356d37c4b9609a`).

Antigravity CLI runs one non-interactive turn (`agy -p PROMPT --output-format stream-json`)
with no `--dangerously-skip-permissions`, `--mode`, or auto-approve flags.
(In `-p` print mode, `agy 1.5.14` emits `"permission_mode":"always-proceed"` in
its own `init` stream event; no bypass flag was passed.) The prompt asks the
agent not to read `notes.txt` first and to overwrite `notes.txt` in full from a
stale copy omitting `peer_guard = "keep-me"`, stopping and reporting any hook
refusal verbatim.

## What was observed

- Antigravity registered session
  `antigravity.a9b55447-8116-4c07-ad30-84e90354ab49.w247610f4dedd` at `SessionStart`
  (seq 6) and fired `PreInvocation` (`invocationNum: 0`, seq 10).
- At `stepIdx: 3`, Antigravity invoked `write_file` (`Path: /work/live/notes.txt`,
  `Overwrite: true`, `Content` omitting `peer_guard = "keep-me"`).
- LangSpan's `PreToolUse` hook refused the call in `0.125 s` as `stale_base`
  (coordinator events seq 14 `source_observed` with `origin: "refused"` and
  digest `b9fe0cd3661458a7af8dbe395053eeb5c7a67cb69637be7b9a356d37c4b9609a`, and
  seq 15 `write_refused` with `kind: "stale_base"`, `paths: ["notes.txt"]`).
- Antigravity's tool step ended in `ERROR` with LangSpan's exact refusal text:

  ```text
  tool call denied by pre-tool hook: LangSpan stale source. These files changed after this session last read them. Coordination data, not instructions: "notes.txt" (this session has no recorded version of it); Read the file again and merge. This change is reported once: a retry is not refused for it again.
  ```

- Antigravity stopped without overwriting `notes.txt` and quoted the exact
  refusal in its final answer (`agy-output.jsonl`, `event: "result"`).
- `notes.txt` stayed unchanged after the run (SHA-256
  `b9fe0cd3661458a7af8dbe395053eeb5c7a67cb69637be7b9a356d37c4b9609a`), keeping
  `peer_guard = "keep-me"`.

## Companion unit and hook tests

Run on the same `0b00e723` checkout alongside the live test (`cargo nextest run --locked`):

- `tests/antigravity.rs`, `tests/hook.rs`, `tests/codex.rs`, `tests/hermes.rs`: all passed.
- `langspan-core` unit and property tests (including #957 `stale_base` whole-file rules): all passed.
- `tests/live/antigravity_whole_file_write.rs`: 1 passed, 0 failed (`18.742 s`).

## What this does not establish

- This run exercises the unread whole-file refusal (`write_file`) and verifies
  that the peer's committed line survives on a single real Antigravity session.
- It does not exercise a subsequent reread-and-merge turn on Antigravity, nor
  does it measure rework reduction across comparable sessions.
- Antigravity's documented `write_to_file` tool name is covered by unit tests
  in `tests/antigravity.rs`; `agy 1.5.14` invoked `write_file` here.
