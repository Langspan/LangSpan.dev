# ADR 0002: Claude Code hook adapter

**Status:** Implemented in M2, following the owner's instruction on 24 November 2026 to begin M2 while the build contract stays Proposed. ADR 0001's guarantee is unchanged.

## Context

M2 connects one native host's edit path to the existing daemon. The contract asks for:

- phase-specific retry identities;
- observations that cannot revive leases;
- no `allow` from the adapter;
- an explicit choice of failure-record mechanism;
- a measured packaging decision.

Event shapes were captured from Claude Code 2.1.331 rather than assumed.

## Decision

- **Entry point:** `langspan hook claude-code --workspace ID --root DIR` handles PreToolUse, PostToolUse and PostToolUseFailure for `Edit` and `Write`, the tools whose shapes were captured. It runs without the async runtime.
  - Measured spawn-to-exit time with a warm daemon is 2.6 ms p50 and 3.7 ms p95 on Linux ([evidence](../evidence/m2-claude-code/README.md)).
  - On that measurement the hook stays in the existing executable. A separate binary would be reconsidered only if macOS or another host measures materially worse against its budget.
- **Retry identity:** `lsh1-<kind>-<32 hex>`, the first 128 bits of SHA-256 over length-prefixed fields: `"langspan-hook-id"`, `"v1"`, kind, adapter, host session ID, and host tool-call ID. Kinds `op`, `register`, `admit` and `complete` use the raw host fields above. The shipped M2 `observe-<phase>` derivation instead uses adapter, the derived session ID and the derived operation ID; this corrects the earlier prose without changing those IDs. M2 workspace registration uses `workspace` over its ID and canonical root. M3 scopes new workspace-registration attempts to the operation as recorded in ADR 0003, so a receipted temporary refusal does not block later attempts forever. Changing this derivation changes the identity of every in-flight retry, so it is versioned (`lsh1`) and pinned by golden vectors.
- **Missing identity:** an event without a usable `session_id` or `tool_use_id` is `unsupported`, and gets no decision. No identity is generated.
- **Host mapping:**
  - a conflict with a current holder, or an edit without an answer → JSON
    `permissionDecision: "deny"`, exit 0;
  - everything else → no stdout, exit 0;
  - argument errors → exit 1, which the host treats as a non-blocking error;
  - `allow` is never used, and the hook never exits 2.

  The installer registers a 5 s host timeout and leaves `onFailure` unset. The adapter's own total deadline is 1.5 s.

  On 6 December 2026, the owner approved bounded retries for pre-tool coordination (issue #1294).
  When the coordinator answers `coordination_unavailable`, the hook resends the same request ID
  and payload. It waits 10 ms before the first retry and doubles the wait up to 50 ms.
  Every wait and call uses the time left before the original deadline, including any shorter
  deadline for that step. If an admission reply is lost, the hook can ask once more with the
  same request to recover the receipt. It checks whether a replayed lease is still valid.
  A conflict follows the existing conflict policy.
- **An edit without an answer waits (24 December 2026).** Until then an edit went through when
  the time ran out. On 23 December 2026 the owner asked that work waits instead of getting
  through when LangSpan cannot answer in time: with many agents that happens exactly when the
  check matters most.
  - While a coordinator runs, the edit is denied (`denied_unanswered`) with one sentence that says
    to make the same edit again. A coordinator runs when `daemon.lock` is held and its socket
    is in place, also when its queue is full and it refuses the connection.
  - No agent is held for longer than 30 seconds. Each session has its own clock, a file in
    `outages/`: its first edit without an answer starts it, and only an answer to an edit of its
    own stops it. After 30 seconds its edits go through. The agent is told once per outage, and
    the edit is reported later as `observed_unadmitted`. A clock that let no edit through for
    10 minutes is from an outage long past and starts again.
  - With no coordinator, or one that is starting or stopping, the hook gives no permission
    decision and exits 0, as before. So do shell commands: only an edit tool's call is held.
- **Interface notices during a turn (issue #214):** `PostToolBatch` tells them after each batch of tool calls. Until 23 December 2026 the installer also added a background `UserPromptSubmit` entry (`--mode between-steps`, `asyncRewake`) that asked the coordinator once a second and woke the model. It is removed: it was one more process per open turn, only an interactive session had it, and Grok, which imports these settings, does not support the field. What only it told is a notice that comes after the turn's last tool call, which now waits for the next prompt. An entry it left behind stays: a new install and `langspan uninstall` don't recognise it, and it runs the prompt hook a second time, so remove it with the old version's `langspan uninstall --apply` or by hand; stored notices with `via: between_steps` still read. A briefing's notices are recorded with `via: briefing` only when the hook reports that its capped text showed them (`interface_shown`). Claude Code's channels, an MCP server pushing events into a session, are a research preview that needs a launch flag and can be switched off by an organization, so they are not used.
  Amended 12 December 2026: inside Grok Build these hooks exit at once; see [ADR 0066](0066-grok-build-native-hooks.md).
- **Observation:** the post-tool event records an `Observe` command, linked to the admission ID derived for the same tool call. It carries the versions the call left (`written`), so one commit records them and, only while that admission is still valid, completes it. Every field of the observe command comes from the host event, and the daemon assigns the time, so a retry is byte-identical.
- **Failure records:** best-effort diagnostics. Each run writes one structured JSON line to stderr with its coverage (`admitted`, `denied`, `denied_unanswered`, `observed`, `late_observation`, `observed_unadmitted`, `unavailable`, `timeout`, `unsupported`, `unknown`). Claude Code 2.1.331 keeps this line in its transcript. There is no local spool in this slice.
- **Installation:**
  - `hooks install|remove claude-code` is a dry run by default.
  - With `--apply` it writes `ROOT/.claude/settings.local.json`, a per-user file, not the team's committed `.claude/settings.json`.
  - It replaces only its own entries and keeps other settings and key order.

## Consequences

- With an unavailable daemon, LangSpan has no record of the call; only the host's transcript does. Coverage counts that need a durable denominator require a spool or another delivery mechanism later.
- A host-side permission denial emits no post-tool event, so its admission is held until the TTL ends (30 s by default).
- A prompt held past the TTL lets the write run unguarded after expiry. It is then recorded as a late observation.
- Duplicate host delivery, changed input under one identity, and an admission committed after the hook gave up are verified only against the real daemon in tests, not produced by the host on demand.
- Adding another host (Codex in M3) reuses the identity scheme with its own adapter name, and needs its own captured shapes and host mapping.
