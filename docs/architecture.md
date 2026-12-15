# Architecture

How LangSpan is built. [Implementation status](IMPLEMENTATION_STATUS.md) holds
what is verified; the [ADRs](adr/0001-local-coordination.md) hold the decisions.

## Components

The implementation is Rust: a pure `langspan-core` crate, a single SQLite
event/receipt store, a Unix-socket daemon, the `langspan` CLI and an
official-SDK stdio MCP adapter. [ADR 0001](adr/0001-local-coordination.md)
records the local foundation. The derived source index lives in
`crates/langspan-graph`. The Win32 calls a native Windows build needs live in
`crates/langspan-windows`, the one crate allowed `unsafe`, which is empty on
other platforms ([ADR 0055](adr/0055-windows.md)).

Wire protocol is version 10 (version 9, 8, 7, 6, 5, 4 and 3 clients are still
answered, in their shapes; ADR 0004, ADR 0007, ADR 0008, ADR 0019, ADR 0020,
ADR 0023; each version maps to a set of named capabilities, and a new wire
field adds a capability, not a version, ADR 0037) and the SQLite schema
marker version 4 (retention, J7 in
[ADR 0025](adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md));
older persisted records remain readable. The
[coordination protocol specification](protocol/README.md) states the part of
the wire protocol another coordinator or client implements (ADR 0043), with JSON
Schemas and scenario vectors that `tests/protocol_conformance.rs` replays
against the core. The
[compatibility policy](adr/0038-store-rollback.md#compatibility-policy) says
what each interface promises across builds.

### Module map

[`scripts/ratchets/namespaces.tsv`](../scripts/ratchets/namespaces.tsv) gives
each module its layer and the allowed same-layer edges; the layout ratchet
holds this table to it ([`tools/gate-checks`](../tools/gate-checks/README.md)). A
namespace may depend on lower layers. [Module decisions and handoffs](plans/1297-module-map.md#decisions-of-6-december-2026)

| Layer | Namespace | Holds |
| --- | --- | --- |
| utility | `text` | text helpers, redaction, source tokens and signature arity |
| | `ids` | ids, `sha256`, `registration` |
| | `time` | `clock`, `local_day`, `zone` |
| | `protocol` | the wire protocol and page budgets |
| | `regions` | `regions`, `breaks` |
| | `hosts` | the host catalog and the hook's port types: `vendor`, `tool_names`, the hosts' session namespaces (`SOURCE`), `HOST_DIRS` and the watcher's limits |
| infrastructure | `fs` | `local`, `file_state`, `input`, `settings_file` |
| | `git` | `git`, `github`, `sha1`, `observer`, `remote` |
| | `process` | child processes |
| | `ipc` | `client`, `autostart` |
| | `store` | the SQLite event store |
| | `graph` | the source index: `graph`, `index_file` |
| | `shell` | shell command parsing and snapshots |
| | `tmux` | the terminal multiplexer adapter |
| | `install` | `install`, install detection (`user_install::detect`), `user_install`, `setup_connection`, `guidance`, `service`, `binary_version` |
| application | `ownership` | `journal`, `lines`, `reformat`, `formatter`, `adopt`, `commit` |
| | `checks` | `integrate`, `landing`, `rewrite`, `auto_check`, `test_output`, `definitions` |
| | `briefing` | the briefing and its render: `since`, `recent`, `trail` |
| | `person` | `today`, `count`, `report`, `status_line`, `notify`, `value` and the usage table |
| | `dispatch` | issue selection, worker launch and publication |
| | `work_mix` | issue-area cache and repository work-mix policy |
| | `hook_workspace` | installed workspace resolution and its deadline |
| | `usage` | transcript reading and per-turn offsets |
| | `dashboard` | the HTTP server and embedded browser assets |
| | `hook` | the hook pipeline and its host adapters: `claude_code`, `codex`, `cursor`, `antigravity`, `hermes`, `between_steps`, `spool`, `wait` |
| | `refactor` | coordinated refactoring |
| | `swarm` | the swarm launcher |
| interface | `daemon` | the daemon |
| | `mcp` | the MCP adapter |
| | `tui` | the terminal user interface |
| | `cli` | the CLI, `demo`, `skill`, `task_skills` |
