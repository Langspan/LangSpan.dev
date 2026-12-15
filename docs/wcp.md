# Workspace coordination protocol (WCP) — v0.1 draft

For the implemented discovery wire contract, see the [WCP 0.1 specification](../spec/wcp/v0.1/spec.md), [JSON Schema](../spec/wcp/v0.1/schema.json) and [bindings](../spec/wcp/v0.1/bindings.md).

> **MCP connects agents to tools. WCP connects agents to each other inside a shared workspace.**

## 1. Abstract

Developers routinely run multiple coding harnesses (Claude Code, Codex, Grok Build, Antigravity, and custom loops) in parallel against the same repository. Because each harness only sees its own session, parallel agents overwrite each other's files, duplicate tasks, thrash shared build caches, and force the human into acting as a copy-paste router and approval bottleneck.

**WCP (Workspace Coordination Protocol)** is a local-first, harness-agnostic coordination protocol for multi-agent engineering. It defines five minimal primitives—**Sessions, Leases, Handoffs, Gate Receipts, and State Streams**—so any harness can share a codebase safely without vendor lock-in, API proxies, or bespoke prompt glue.

**Reference implementation:** [LangSpan](https://github.com/Langspan/LangSpan.dev)

## 2. Design goals & non-goals

- **Local-first & zero lock-in:** Runs locally over CLI/JSON, native harness hooks, local IPC, or MCP. Developers keep their existing harnesses and subscriptions.
- **Deterministic over prose:** Collisions, build budgets, and ship boundaries are enforced by leases and verifiable receipts, not polite instructions in a system prompt.
- **Single state model, three surfaces:** One canonical state stream powers an interactive **TUI**, an ambient **in-harness status bar**, and **100% headless** scripts identically.
- **Non-goals:** WCP is *not* an LLM API wrapper, a chat UI, a model-to-tool transport (use MCP), or a prompt/playbook framework.
- **Cross-host coordination:** Coordination across hosts is out of scope for v0.1. PID liveness is single-host.

## 3. Core primitives

The following fields define the WCP contract. Section 6 lists LangSpan support.

| Primitive | Purpose | Required fields |
| --- | --- | --- |
| **Session** | Identifies a live agent attached to a workspace or worktree. | `session_id`, `harness`, `role` (`lead`, `worker` or `observer`), `workspace_root`, `worktree`, `pid`, `started_at` |
| **Lease** | Time- and liveness-bounded claim over a typed resource. | `lease_id`, `session_id`, `kind` (`file`, `task` or `build`), `scope`, `mode` (`exclusive` or `shared`), `ttl_ms`, `expires_at` |
| **Handoff (Rebind)** | Atomic transfer of task ownership **and** claim history across sessions or harnesses. | `handoff_id`, `task_id`, `from_session_id`, `to_session_id`, `reason`, `transferred_at` |
| **Gate Receipt** | Deterministic pass/fail proof pinned to an exact repository revision (`oid`). | `receipt_id`, `oid` (SHA-1 or SHA-256), `gate`, `door` (`two-way` or `one-way`), `verdict` (`pass`, `fail` or `hold`), `evidence` |
| **State Stream** | Canonical snapshot + append-only event feed for all UIs and automation. | `seq`, `timestamp`, `event_type`, `payload`, `summary` (`active`, `waiting`, `needs_human`, `collisions_avoided`) |

### Overlapping scope

Within a workspace, two file scopes overlap if they cover at least one common path. A file scope covers its named path. A directory lease overlaps every file under it, including files in subdirectories. A glob scope covers the paths that match its pattern. Two globs overlap if a path matches both. A rename touches both the old and new path. The coordinator checks both before granting the lease.

LangSpan compares normalized, workspace-relative paths by exact match. On a matching path, it allows two located edits when they name different symbols and neither symbol contains the other. It also allows disjoint line ranges from the same file version. A whole-file edit conflicts with either region type. A symbol region conflicts with a line region. A shell `mv old new` that the hook can parse admits both paths. A symbol rename also holds the new name (`renamed_to`), so a peer cannot edit a definition under the name it is about to take. The hook does not lease a shell command outside its small grammar, such as `git mv`, in advance. It compares the workspace before and after the command ([ADR 0011](adr/0011-shell-writes.md)). Directory and glob scopes are Planned. LangSpan treats directory names and `*` literally. See the [admission rules](../crates/langspan-core/src/admission.rs) and [shell rename tests](../src/shell.rs).

### Lease compatibility

For overlapping scopes, the coordinator checks the requested mode against every active holder.

| Held mode | Requested `exclusive` | Requested `shared` |
| --- | --- | --- |
| `exclusive` | Conflict | Conflict |
| `shared` | Conflict | Compatible |

LangSpan supports only exclusive file leases. Shared mode and the task and build lease kinds are Planned.

### Lease expiry

The coordinator decides expiry using its own monotonic clock, never the agent's clock. It adds the requested time to live (`ttl_ms`) to its current clock reading.

LangSpan accepts a TTL of 1 to 60,000 ms. Its daemon counts monotonic time since boot, including sleep. It compares readings only on the same machine. A coordinator restart invalidates active leases from the previous generation. See the [daemon clock](../src/time/clock.rs) and [coordinator boot logic](../crates/langspan-core/src/lib.rs).

## 4. Protocol invariants (MUST hold)

1. **Mutual Exclusion:** At most one active session holds an `exclusive` lease on any overlapping scope at any instant, and no `shared` lease overlaps it.
2. **Crash Liveness:** Every lease expires automatically on TTL expiry or holder PID exit; crashed agents cannot wedge a workspace or build budget. Expiry is measured on the coordinator's monotonic clock.
3. **Non-Blocking Contention:** Attempting to acquire a held lease or exceed the build budget NEVER silently overwrites or hangs indefinitely. The coordinator answers within a bounded refusal latency stated by the binding. Its structured refusal contains the active holder, the conflicting scope and a `retry_after_ms` queue/backoff hint.
4. **History-Preserving Handoffs:** Rebinding a task from Session A to Session B atomically transfers both current ownership and prior claim history so attribution and take-backs remain replayable; ended sessions cannot receive new attribution.
5. **Revision-Pinned Gates:** A `Gate Receipt` is valid only for the exact `oid` it verified. A change to the tree the gate covered invalidates the receipt; a change outside that tree does not. `two-way` changes may proceed autonomously on green receipts; `one-way` doors surface an explicit `hold`.
6. **Surface Reconciliation:** Every conformant consumer (TUI, status bar, headless JSON) derives its counts from the same `State Stream`, guaranteeing `active + waiting + needs_human == total` with zero drift across surfaces.

For invariant 3, LangSpan returns `Outcome::Conflict` with a `holders` list. Each entry names the holder's `session_id`, `lease_id`, conflicting `paths` and holder's `regions`. The default policy is `refuse`. The `wait` policy waits at most 2,000 ms and shortens the wait to fit the remaining hook budget. The hook returns its decision within its budget, which is at most 4 seconds. The CLI `--json` and MCP bindings attach `retry_after_ms` (2,000 ms) on literal `Outcome::Conflict` refusals while preserving frozen core and IPC wire vectors; `Outcome::SemanticConflict` carries `retry_after_ms` directly (clamped to 1..=2,000 ms). See the [conflict outcome](../crates/langspan-core/src/outcome.rs) and [coordination policies](adr/0036-coordination-policies.md).

## 5. Wire bindings & adoption

A harness becomes WCP-compliant through any of three thin bindings—no core model changes required:

- **Native Hooks (zero-friction path):** Pre-tool / post-tool / session lifecycle hooks call the local WCP binary with JSON on stdin and receive allow/refuse decisions on exit code + stdout.
- **CLI / JSON:** Direct subcommands (`session`, `claim`, `release`, `handoff`, `gate`, `status --json`, `watch --ndjson`) for scripts and autonomous loops. See [Conformance](#conformance) for the supported operations.
- **MCP Bridge:** Optional MCP server exposing the same WCP primitives to harnesses that prefer tool calls over shell hooks.

## 6. Conformance & evolution

WCP follows semantic versioning (`wcp/0.1`). Implementations MUST validate the protocol version on read and reject unsupported breaking versions. LangSpan's JSON-RPC discovery method `wcp/initialize` negotiates `protocolVersion` `"0.1"`. Its [coordination wire protocol](protocol/README.md) uses numeric versions 3 through 10.

LangSpan's implemented invariants are checked by deterministic simulation (DST) and property tests. The [property tests](../crates/langspan-core/tests/properties.rs) cover file exclusivity, lease termination, replay and repeated requests. The [store simulations](../src/store/sim_tests.rs) run seeded scenarios. A [bounded TLA+ lease ownership model](evidence/models/lease-ownership/README.md) provides additional evidence. A stateright model of lease exclusivity and handoff replay is Planned.

### Conformance

Built means LangSpan provides the behavior named in the row. Development build only identifies behavior added after the latest release. Partial identifies the implemented subset. Planned identifies work still needed for WCP v0.1.

| Item | LangSpan status | Evidence |
| --- | --- | --- |
| Session | Partial | `langspan session start ID WORKSPACE --request-id KEY` and `langspan session attach-pid SESSION PID --request-id KEY` ([`src/cli/request.rs`](../src/cli/request.rs)) register and bind sessions; `langspan session list` and `langspan session show ID` ([`sessions`](../src/cli/wcp.rs)) inspect them. The full WCP field set is Planned. |
| Lease file | Built | [File admission](../crates/langspan-core/src/admission.rs) grants exclusive leases over literal paths with optional regions. Directory and glob scopes are Planned. |
| Lease task | Planned | Task lease kind. |
| Lease build | Planned | Build lease kind and budget admission. |
| Lease shared mode | Planned | Shared access to overlapping scope. |
| Handoff | Partial | [Swarm member rebind](../crates/langspan-core/src/swarm.rs) records the replacement and invalidates the old leases. A WCP handoff record that transfers task claim history is Planned. |
| Gate Receipt | Partial | [`CheckRecord`](../crates/langspan-core/src/checks.rs) records the result, `tree_oid` and `head_oid`, and `langspan gate status [OID] [--root DIR]` ([`gate`](../src/cli/wcp.rs)) queries receipts by commit tree. Repository policy controls one-way doors. A receipt-level `door` and `hold` verdict are Planned. |
| State Stream | Partial | [`StateSummary`](../crates/langspan-core/src/summary.rs) (`state_summary`), `langspan status --json` ([`status_json`](../src/person/watch.rs)), `langspan watch --ndjson` ([`watch::run`](../src/cli/run/watch.rs), [`watch`](../src/person/watch.rs)) and `langspan events` provide snapshots, event sequence feeds and summary counts. Per-event `timestamp` and `payload` fields on `watch --ndjson` are Planned. |
| `StateSummary` | Built | [`StateSummary`](../crates/langspan-core/src/summary.rs) and [`state_summary`](../crates/langspan-core/src/summary.rs) compute canonical session buckets (`active`, `waiting`, `needs_human`, `total`, `settled`, `snoozed`) and daily counts; served via `Command::StateSummary` ([`command.rs`](../crates/langspan-core/src/command.rs), [`outcome.rs`](../crates/langspan-core/src/outcome.rs)) in [`src/store.rs`](../src/store.rs) (`Store::stored`) and [`src/store/reads.rs`](../src/store/reads.rs) (`Store::daily`), and consumed by `langspan status --json` ([`status_json`](../src/person/watch.rs)), `langspan watch --ndjson` ([`watch`](../src/person/watch.rs)) and `langspan statusline` ([`summary_text`](../src/person/status_line.rs)). |
| Summary `needs_human` | Built | `StateSummary.needs_human` in [`crates/langspan-core/src/summary.rs`](../crates/langspan-core/src/summary.rs) (`state_summary`) counts joined swarm members waiting on `WaitKind::Permission` or `WaitKind::Question`. |
| Summary `collisions_avoided` | Built | `StateSummary.collisions_avoided_today` in [`crates/langspan-core/src/summary.rs`](../crates/langspan-core/src/summary.rs) (`state_summary`) counts today's conflict `WriteRefused` and admitted `WriteWaited` events via [`today_scoped`](../crates/langspan-core/src/today.rs). |
| Invariant 1 — Mutual Exclusion | Partial | [`a_file_has_at_most_one_live_holder`](../crates/langspan-core/tests/properties.rs) checks exclusive file leases. Directory and glob overlap and shared mode are Planned. |
| Invariant 2 — Crash Liveness | Partial | [Admission](../crates/langspan-core/src/admission.rs) bounds TTL at 60 seconds. A [coordinator restart](../crates/langspan-core/src/lib.rs) invalidates every active lease. A [process exit observation](../crates/langspan-core/src/sessions/process.rs) keeps the binding. Immediate release on observed exit is Planned. |
| Invariant 3 — Non-Blocking Contention | Partial | [Conflict outcomes](../crates/langspan-core/src/outcome.rs) name the holders. [Wait policy](adr/0036-coordination-policies.md) bounds the wait. CLI `--json` and MCP attach `retry_after_ms` on literal conflicts, and `Outcome::SemanticConflict` carries it directly. Build budgets and raw IPC `Outcome::Conflict` `retry_after_ms` are Planned. |
| Semantic conflicts (`-32005`) | Partial | Off by default. Enabling semantic blocking by default is Planned ([ADR 0067](adr/0067-block-direct-dependents-of-a-held-exported-symbol.md)). With the switch on, a held claim or signature change on an exported symbol (bare `pub` in Rust, the language's export rule elsewhere) refuses a 1-hop importer whose import resolves to the holder's module and names the symbol. Daemon tests cover Rust only. Unresolved imports, private or body-only edits and 2+ hop dependents never block. A cold graph falls back to literal locks with `semantic_status: "cold"`. MCP maps the refusal to `-32005` with holder, symbol, edge, scopes and `retry_after_ms`. The `wait` policy polls `Holders` and resumes on release or handoff ([daemon tests](../tests/daemon/semantic.rs)). When blocking is enabled, Map draws the live edge between the holder and the refused importer ([#1595](https://github.com/Langspan/LangSpan.dev/pull/1595), merged after 0.62.0). |
| JSON-RPC discovery | Development build only (absent from 0.62.x) | Send one newline-terminated `{"jsonrpc":"2.0","id":1,"method":"wcp/initialize","params":{"protocolVersion":"0.1"}}` per local IPC connection, or one frame per line to `langspan wcp` on stdio. The result contains `structured.protocolVersion`, `structured.capabilities`, a summary of at most 512 bytes and `door: "two-way"`. An unsupported version returns `-32004` and the supported version. Capabilities describe the installed coordinator’s file leases, handoff notes, check receipts, events and bundled skills. Task and build leases report `planned`. When semantic blocking is enabled, `conflicts.semantic` reports `{"maxHops":1,"mode":"block"}`. Sessions, exclusive file leases, handoffs, gates, state snapshots and event notifications are Built on local IPC and stdio NDJSON. Task leases, build leases and shared mode stay Planned. [Discovery tests](../tests/daemon/wcp.rs) and [operation tests](../tests/wcp_jsonrpc.rs) |
| Invariant 4 — History-Preserving Handoffs | Partial | [`member_rebind_replays_its_receipt_and_invalidates_the_old_grant`](../tests/store.rs) checks rebind replay. [Replacement checks](../crates/langspan-core/src/swarm/rebind.rs) refuse later admissions from the replaced session. Task claim history transfer is Planned. |
| Invariant 5 — Revision-Pinned Gates | Partial | [Landing](../README.md#how-it-works) requires a passing check for the exact combined tree. [`CheckRecord`](../crates/langspan-core/src/checks.rs) pins each result to `tree_oid` and sets `changed_since` when a working-tree check goes stale. A one-way `hold` on the receipt is Planned. |
| Invariant 6 — Surface Reconciliation | Partial | [`state_summary`](../crates/langspan-core/src/summary.rs) computes `total = active + waiting + needs_human`, and [`summary_partitions_local_dashboard_sessions`](../crates/langspan-core/tests/state_summary.rs) checks the count identity. Cross-surface parity across the TUI, status bar and headless JSON is Planned. |
| Native hooks | Built | [Hook adapter](../src/hook.rs) and [hook CLI](../src/cli/hook.rs). |
| CLI / JSON | Partial | Built: `session`, `claim`, `release`, `handoff`, `gate status`, `status --json` and `watch --ndjson`. `langspan handoff SESSION TEXT [PATH...] --request-id KEY` leaves one line for the next session. Planned: `handoff` ownership transfer, `claim --shared` and `gate run`. The [CLI request binding](../src/cli/request.rs) also provides lower-level commands including `admit`, `complete` and `events`. |
| CLI `session` | Built | `langspan session list` and `langspan session show ID` in [`src/cli/wcp.rs`](../src/cli/wcp.rs) (`wcp::run`, `sessions`, dispatched from [`src/cli/run.rs`](../src/cli/run.rs)), reading `Command::Status` against [`State`](../crates/langspan-core/src/state.rs); `langspan session start ID WORKSPACE --request-id KEY` and `langspan session attach-pid SESSION PID --request-id KEY` in [`src/cli/request.rs`](../src/cli/request.rs) (`request` -> `Command::SessionRegister`, `Command::ObserveSessionLiveness`). |
| CLI `claim` | Built | `langspan claim PATH... --session ID --request-id KEY [--ttl-ms N]` in [`src/cli/request.rs`](../src/cli/request.rs) (`request`, `admit` -> `Command::Admit`), backed by [file admission](../crates/langspan-core/src/admission.rs). Refuses `--shared` (exit 2). |
| CLI `release` | Built | `langspan release PATH... --session ID` in [`src/cli/wcp.rs`](../src/cli/wcp.rs) (`wcp::run`, `release` -> `Command::Complete`), backed by [`crates/langspan-core/src/admission.rs`](../crates/langspan-core/src/admission.rs) (`decide_complete`). |
| CLI `gate status` | Built | `langspan gate status [OID] [--root DIR]` in [`src/cli/wcp.rs`](../src/cli/wcp.rs) (`wcp::run`, `gate` -> `Command::CheckStatus`), backed by [`CheckRecord`](../crates/langspan-core/src/checks.rs). `gate run`, `door` and `hold` verdicts are Planned. |
| CLI `watch --ndjson` | Built | `langspan watch --ndjson` in [`src/cli/run/watch.rs`](../src/cli/run/watch.rs) (`watch::run`) and [`src/person/watch.rs`](../src/person/watch.rs) (`watch`, `stream`), emitting an initial `snapshot` (`seq`, `summary`) and `event` lines (`seq`, `event_type`, `summary`) using [`state_summary`](../crates/langspan-core/src/summary.rs) and `Command::Events`. |
| MCP bridge | Development build only (absent from 0.62.x) | [`langspan mcp --tools wcp`](usage/mcp.md) lists workspace and session registration, file admission and completion, handoff messages and workspace activity. The [WCP skill](../src/cli/task_skills/wcp.md) is bundled with that build. |
| Protocol version validation | Built | The [protocol version bounds](../crates/langspan-core/src/protocol.rs) cover versions 3 through 10. The daemon answers each in its own shape. |
| SHA-1/SHA-256 `oid` | Built | [`Oid`](../src/git/oid.rs) accepts 40 hexadecimal digits for SHA-1 or 64 for SHA-256. |
