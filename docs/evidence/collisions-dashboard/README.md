# Open collisions in the recap and on the dashboard (issue #798)

`scenario.sh` starts a real coordinator, drives three Claude Code sessions in
one checkout through the real `langspan hook` executable, and leaves one write
refused because the file changed since the session read it. It then starts
`langspan dashboard` against that daemon. The hook events are constructed; no
Claude Code process runs.

```sh
cargo build --locked
bash docs/evidence/collisions-dashboard/scenario.sh target/debug/langspan
```

## What the run showed

Run on macOS with langspan 0.25.0 (a debug build of the change), one run.

The refusal came back from the hook as `denied_stale`. The dashboard's
`/api/state` then carried, under `dashboard.collisions`, one open item:

```json
{"id": "c-52", "kind": "stale", "workspace_id": "billing",
 "paths": ["src/invoice.rs"],
 "sessions": ["claude-code.11111111-0000-4000-8000-00000000000a",
              "claude-code.22222222-0000-4000-8000-00000000000b"],
 "at_ms": 1796045494579, "state": "open"}
```

Google Chrome, headless, loaded the dashboard page and drew this record in the
Coordination evidence list beside the refusal it came from:

```text
Edit refused: file changed since it was read  5 min ago
  claude-code.11111111-...-00000000000a · src/invoice.rs
Collision to reconcile: stale  5 min ago
  claude-code.11111111-...-00000000000a vs claude-code.22222222-...-00000000000b · src/invoice.rs
```

`node scripts/dashboard-browser-check.mjs --state-dir DIR --screens-only` ran
against the same coordinator and finished without a failed check. It saves
screenshots of the Live and Value views and does not read the evidence list, so
the list above is from the page's own DOM.

The recap's side is `tests/line_ownership.rs`,
`an_unread_lines_refusal_is_an_open_collision_until_the_retry_is_admitted`: a
real daemon, where the recap and the dashboard carry the item a refusal opened
and carry none after the refused session's admitted retry.

A delivered list shows what the page draws, not that anyone changed an approach
because of it ([mission](../../mission.md#what-success-means)).
