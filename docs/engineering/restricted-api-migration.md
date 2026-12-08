# Process and sleep migration order

The [restricted-API baseline](../../scripts/ratchets/restricted-apis.tsv) counts constructor and sleep sites. A constructor can serve several commands. The tables classify the 28 process sites in 20 files and the 43 sleep sites in 30 files at step 2 of #1161. Paths start at the repository root. Within each table, migrate from top to bottom, one module per commit. Migrate a module's related waits with its process operation.

## Starting processes

Short commands move to `process::bounded` with a caller-owned deadline and bounded output. For background work, the named lifecycle owner must retain cancellation and child cleanup across the handoff. Interactive operations transfer the terminal with no timeout. A named exception identifies the adapter responsible for controlling a direct call.

| Module | Sites and lifecycle | Proposed owner and behavior to preserve |
| --- | --- | --- |
| `src/process.rs` | 1 short | The process-list adapter runs `ps` through `bounded`, with a complete listing or an overflow error. |
| `src/value/gh.rs` | 1 short | Value runs `gh` through `bounded`. Keep the complete-answer limit and the status-only mode. |
| `src/person/notify.rs` | 1 short | The notification adapter runs the system notifier through `bounded`, including its busy-executable retry. |
| `src/install/service.rs` | 1 short | The service adapter bounds the service-manager command. The installed service has its own lifetime. |
| `src/ownership/commit_mine.rs` | 1 short | Migrated. Ownership selects the older-Git hook and interprets its result. `process::bounded::run_hook_executable` runs it in the repository with the supplied arguments, private-index environment and timeout. Both output streams go to stderr. |
| `src/integrate.rs` | 1 short | The process adapter runs the owner's check to its deadline. Preserve live combined output or the landing log, the capture limit and cleanup of remaining group members on exit. |
| `src/landing/quarantine.rs` | 1 short | The landing owner already sends the `gh issue view` probe through `bounded`. Move construction behind that operation. |
| `src/dashboard.rs` | 1 short | The dashboard launches the OS URL opener asynchronously through the process adapter. Bound the launcher while preserving the browser's independent lifetime. |
| `src/auto_check.rs` | 1 lifecycle | The automatic-check worker owns its registered group, cancellation on later work or shutdown, output reader and run deadline. |
| `src/cli/conformance.rs` | 1 lifecycle | The replay adapter owns one protocol child across requests. Retain per-reply deadlines, stdin closure, cancellation and reaping. |
| `src/ipc/autostart.rs` | 1 lifecycle | Daemon startup hands ownership to the detached coordinator. Stop the identified daemon and observe release of its lock. |
| `src/cli/demo.rs` | 1 lifecycle | The demo owns and stops its isolated daemon and reaps it on cleanup. |
| `src/dispatch/host.rs` | 4 short, 2 lifecycle | The host adapter bounds the Codex login and two sandbox probes and the Cursor status probe. Dispatch owns the ordinary worker and native app-server until completion or cancellation. Preserve the probe's bounded prefix when a helper keeps a pipe open. |
| `src/daemon/wake_worker.rs` | 1 lifecycle | The wake worker owns the agent group, cancellation, termination grace period and final observation. |
| `src/landing/follow.rs` | 1 lifecycle | The promotion follower owns its detached run, lock, stop and log after the submitting process exits. Coordinate with the delivery owner. |
| `src/landing/submission.rs` | 1 lifecycle | The landing supervisor owns the detached resume child, cancellation and recovery under the receipt and owner lock. Coordinate with the delivery owner. |
| `src/cli/live.rs` | 1 interactive | The terminal adapter transfers the restored Live terminal to start, setup or dashboard and preserves the destination's exit status. |
| `src/cli/setup/dashboard_offer.rs` | 1 interactive | Migrated. After confirmation, setup passes the state directory and optional explicit home to `process::terminal::open_dashboard`. This standard-library adapter hands the terminal and Ctrl-C to the dashboard on Unix and waits for its exit on other platforms. |
| `src/tmux.rs` | 4 named exceptions | Name the tmux adapter for the session probe, version probe, private server creation and socket-targeted command builder. These control clients already run through bounded `run_tmux`. Keep the server and panes alive after the client exits. |
| `src/tmux/handoff.rs` | 1 interactive | Done in 9de69b2a: the tmux adapter owns interactive attach as its own operation, keeping the owner's terminal, environment cleanup and `exec` semantics without a deadline. Name it as a process exception. |

Process totals are 12 short commands, 9 lifecycle sites, 3 terminal handoffs and 4 proposed exception sites. Defer the last two modules to the Return to swarm owner (#1151), including any CLI wiring.

## Waiting and pacing

Keep a deadline when it sets a retry budget, caps polling, throttles a failing listener or schedules a periodic pass. A positive observation still determines readiness or completion. Where elapsed time stands in for an event, the table names what to observe. Fixture waits need a deadline for a failed test to exit even after they gain an explicit release.

| Module | Sites and purpose | Proposed owner and condition |
| --- | --- | --- |
| `src/process.rs` | 1 keep | Process adapter checks for listing exit within the listing deadline. |
| `src/value/gh.rs` | 1 keep | Bounded process runner observes `gh` exit before the caller's deadline. |
| `src/person/notify.rs` | 2 keep | Notification adapter retries an executable-busy spawn. The process runner observes exit within the notification deadline. |
| `src/install/service.rs` | 1 keep | Process runner observes the service-manager command exit within its budget. |
| `src/ownership/commit_mine.rs` | 1 keep | Process runner observes the fallback hook's exit within the hook deadline. |
| `src/integrate.rs` | 1 keep | Process runner waits for the check group leader to exit within the gate budget. |
| `src/integrate/catch_up.rs` | 1 keep | Catch-up retries the pending index update after a lock conflict, with an attempt limit and git deadline. |
| `crates/langspan-windows/src/pipe_client.rs` | 1 keep | Windows transport retries a busy named pipe within the remaining connect budget. |
| `src/ipc/autostart.rs` | 4 keep | Daemon startup and shutdown observe endpoint readiness or lock release before signalling, release after signalling, the startup lock, and readiness after spawn. Each has a deadline. |
| `src/cli/setup.rs` | 1 keep | Coordinator setup probes the endpoint within its readiness budget after installing the service. |
| `src/cli/demo.rs` | 1 keep | Demo startup checks that the endpoint accepts connections and that its daemon is still running. |
| `src/auto_check.rs` | 3 keep | The check worker waits for registered runs to drain on cancellation, retries the same report request on a busy queue, and observes child exit, cancellation or deadline. |
| `src/cli/conformance.rs` | 1 keep | The replay adapter observes child exit after closing stdin, within the finish deadline. |
| `src/daemon/wake_worker.rs` | 1 keep | The wake owner checks agent exit, registration, cancellation and the deadlines for termination and forced stop. |
| `src/hook/admit.rs` | 1 keep | Hook admission checks the holders again within its wait budget. |
| `src/hook/between_steps.rs` | 2 keep | The watcher backs off on coordinator failure and polls for a notice or closed turn within the watch limit. Preserve retry identity after transport failure. |
| `src/refactor/recipe.rs` | 1 keep | The recipe retries a later step refused for an outdated index within its deadline. |
| `src/landing.rs` | 3 keep | The landing queue retries a failed request, polls a queued turn and retries overflow within the caller's wait. Only the coordinator grants the turn. |
| `src/daemon/endpoint.rs` | 1 keep | The local listener throttles another accept attempt after a failure. |
| `src/daemon/websocket.rs` | 1 keep | The WebSocket listener backs off after a failed TCP accept. |
| `src/mcp/channel.rs` | 1 keep | The MCP push listener backs off before reconnecting. |
| `src/cli/dispatch.rs` | 1 keep | The dispatch scheduler sets the next pass from the configured interval. |
| `src/daemon/remote_worker.rs` | 2 keep | The daemon's host observer and remote worker each own a recurring check deadline. |
| `src/mcp.rs` | 1 keep | The MCP tool-list watcher samples hook activity and its quiet-time expiry until the transport closes. |
| `src/mcp/subscribe.rs` | 1 keep | The subscription owner rate-limits update checks and compares event sequence numbers before notifying the client. |
| `src/dashboard.rs` | 1 keep, 1 replace | The HTTP listener backs off after accept failure. For redirect-file cleanup, have the dashboard observe the browser request for that launch, with an expiry for abandoned launches. Opener exit alone cannot confirm the browser read the file. |
| `src/daemon/index_worker.rs` | 1 keep, 1 replace | The report fixture already observes gate-file removal with a timeout. Replace the forced index-open delay with a fixture gate that confirms entry and releases startup after the test has issued its competing request. |
| `src/store/report_reader.rs` | 1 replace | The report fixture observes the existing reader-entered marker. Release that reader explicitly after the concurrent admission or hook returns. |
| `src/store/retention.rs` | 1 replace | The compaction fixture signals that the transaction has reached the point before commit. Hold there until the test kills the daemon or releases the transaction. |
| `src/cli/setup/brand.rs` | 2 UI | The setup animation owns the open and closed frame durations of one blink. |

Sleep totals are 37 deadline, retry or scheduled waits to keep, 4 waits to replace with observations and 2 animation delays.
