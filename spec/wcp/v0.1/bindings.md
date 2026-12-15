# WCP 0.1 bindings

Send `wcp/initialize` directly over local IPC or via `langspan wcp` on
stdio. Native hooks and MCP tools have no discovery entry point.
The table maps coordinator operations to their existing adapters.
IPC command names below belong to LangSpan's versioned command protocol.
A dash means the surface has no direct binding for that operation.

| Operation | IPC | Native hook | CLI (after `langspan`) | MCP tool |
| --- | --- | --- | --- | --- |
| Discover | `wcp/initialize` (JSON-RPC) | — | `wcp` | — |
| Register session | `SessionRegister` | Session startup | `session start` | `langspan_session_register` |
| Claim files | `Admit` | Before a supported write | `claim` / `admit` | `langspan_admit` |
| Complete file lease | `Complete` | After the admitted write | `release` / `complete` | `langspan_complete` |
| Leave handoff note | `Handoff` | — | `handoff` | `langspan_handoff` |
| Look up check receipt | `CheckStatus` | — | `gate status` | — |
| Read events | `Events` | — | `events` | `langspan_events` |
| Read state | `Status` | — | `status --json` (composite view) | `langspan_status` |

`gates` refers to check receipts. The CLI `integrate check` and MCP tool
`langspan_integrate_check` run the check on a combined tree. The `skills`
flag describes bundled host instructions. Neither introduces a JSON-RPC
method. Hook event names and supported writes vary by host. Existing MCP
tool names retain their native arguments and results.
