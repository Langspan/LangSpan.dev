# WCP 0.1 bindings

Send `wcp/initialize` directly over local IPC or via `langspan wcp` on
stdio. Native hooks and MCP tools have no discovery entry point.
The table maps coordinator operations to their existing adapters.
Discovery uses a JSON-RPC method. For every other IPC row, use the listed
value in the versioned command protocol's `command.op` field.
A dash means the surface has no direct binding for that operation.

| Operation | IPC | Native hook | CLI (after `langspan`) | MCP tool |
| --- | --- | --- | --- | --- |
| Discover | `wcp/initialize` (JSON-RPC) | — | `wcp` | — |
| Register session | `session_register` | Session startup | `session start` | `langspan_session_register` |
| Claim files | `admit` | Before a supported write | `claim` / `admit` | `langspan_admit` |
| Complete file lease | `complete` | After the admitted write | `release` / `complete` | `langspan_complete` |
| Leave handoff note | `handoff` | — | `handoff` | `langspan_handoff` |
| Look up check receipt | `check_status` | — | `gate status` | — |
| Read events | `events` | — | `events` | `langspan_events` |
| Read state | `status` | — | `status --json` (composite view) | `langspan_status` |

`gates` refers to check receipts. The CLI `integrate check` and MCP tool
`langspan_integrate_check` run the check on a combined tree. The `skills`
flag describes bundled host instructions. Neither introduces a JSON-RPC
method. Hook event names and supported writes vary by host. Existing MCP
tool names retain their native arguments and results.
