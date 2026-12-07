# Module ownership for issue 1297

Keep dispatch with the code that starts workers. Give Value and dispatch one owner for the work-mix policy. Keep the dashboard's browser assets until the owner decides which browser, phone and replay operations still ship. These choices affect different callers and can be decided separately.

| Placement at the start of this slice | Rust files | Result |
| --- | ---: | --- |
| Settled | 372 | Keep the current home. |
| Unambiguous | 2 | Both moves are complete. |
| Owner decision | 91 | Decide 21 questions. Children that move with a parent share its decision. |
| Total | 465 | 390 adapter and binary files, 75 pure-core files. |

The baseline is trunk `151484f3`. Trunk still had the same source paths at `614553ef`. The inventory shows the paths after the two moves. Count one tracked `.rs` file per placement, including crate roots and test modules. Inline modules belong to their enclosing file. The 19 assets have a separate inventory. The earlier path map records the 85 top-level files at `46bbe84b`. This baseline has 41, including `skill.md`. [Original path map and script consumers](../architecture.md#path-map) · [Issue 1297](https://github.com/Langspan/LangSpan.dev/issues/1297)

## Unambiguous move plan

1. Move `src/usage/report.rs` to `src/person/usage_report.rs`. The table reads an outcome and the owner's prices. It has no transcript-reading responsibility. Keep the existing `usage::print` entry used by `cli/render.rs`. The new module is crate-private. [Usage surfaces and accounting](../adr/0019-person-facing-surfaces-and-usage-accounting.md)
2. Move `src/hook_workspace/watch_turn.rs` to `src/between_steps/watch_turn.rs`. The hook records a prompt or stop. The watcher takes the polling lock and reads the boundary. Both callers now name the watcher. Workspace resolution keeps its deadline and registration logic. [Watcher lifetime](../usage/automatic-peer-briefings.md#when-the-watcher-exits)

Each implementation moved byte for byte. Each has its own dependency node. Planting `use crate::mcp::serve;` in each implementation produced a cycle failure before and after the move. The usage table's public-item baseline followed the file. The watcher role permits the hook and watcher to reach the turn marker. Nine focused tests passed, including the CLI price-file case and all five watcher lifetime cases. [Usage command test](../../tests/usage_hook.rs) · [Watcher lifetime tests](../../tests/between_steps/lifetime.rs)

## Decisions for the owner

Read each choice once for all the files that name it in the inventory. For a subtree move, keep the child names and relative paths. A public-interface choice concerns a Rust path that the separate binary, tests or another crate can import. Keep the current entry until its named callers have migrated and the owner approves removing that path. Use the CLI, hook and wire contracts as independent checks. [Compatibility policy](../adr/0038-store-rollback.md#compatibility-policy)

### Ownership

| Choice | Recommendation | Why |
| --- | --- | --- |
| Dispatch | Keep `src/dispatch.rs` and its children as the dispatch application. Amend the old `person/dispatch` target. | `cli/dispatch.rs` calls a worker launcher. Dispatch owns admission to its queue, worker processes, commit evidence and publication. A report reader needs none of that authority. [Dispatch decision](../adr/0059-dispatch-agents-from-an-issue-queue.md) |
| Issue areas | Give `src/issue_areas.rs` and `src/value/policy.rs` one application owner for work mix. Place them at `src/work_mix/issue_areas.rs` and `src/work_mix/policy.rs`. | Value writes the bounded label cache, the hook reads it for a limit and dispatch reads the policy to select work. The historical line-ownership target would force the hook through the worktree API for an issue label. [Work-mix consumers](../adr/0059-dispatch-agents-from-an-issue-queue.md#decision) |
| Value | Place the shared reporting code at `src/person/value/`. Keep the queue projection with the report. Move its GitHub and policy helpers under their separate decisions. | The terminal and web server consume the same answer. Landing supplies queue facts. Neither display owns their calculation. Coordinate landing's import after qualification. [Value decision](../adr/0045-dashboard-value-view.md) |
| GitHub operations | Give bounded GitHub CLI access in `value/gh.rs` an infrastructure home at `src/git/github.rs`. Keep report-specific caching with Value if the interface is split. | Dispatch uses repository identification, executable discovery and command execution. Promotion uses repository identification, too. Moving all three callers through person-facing reports would give reporting an infrastructure responsibility. [GitHub boundary](../adr/0045-dashboard-value-view.md#stride-for-the-gh-boundary) |
| Connection evidence | Put `client/setup_connection.rs` under `src/install/setup_connection.rs`. Let setup start an attempt and let hook and MCP record their own receipts. | The guide accepts a new hook session followed by a matching MCP receipt. A socket connection alone cannot verify setup. The current client child calls `client::full_state` as one input. |
| Workspace resolution | Keep `src/hook_workspace.rs` and `hook_workspace/deadline.rs` as the shared application owner for resolving an installed workspace. Amend the old `hook/hook_workspace` target. | Host adapters, the watcher and swarm preflight use the resolver. Moving it behind the hook pipeline would broaden the import permissions those callers need. Keep session entry in `hook/workspace.rs`. [Adapter import rules](../architecture.md#module-map) |
| Transcript reader | Keep transcript parsing and per-turn offsets in `src/usage.rs` and `src/usage/turn.rs`. Keep the report under `person`. | `hook/usage.rs` records turns. `person/tokens.rs` reads counts for reports. The public reader `usage::read_new` has integration callers. Approve this narrower assignment in place of moving the whole accounting module under reports. |
| Shared core operations | Keep the single `decide`, `apply` and crate-root exports. Give message reachability and sent outcomes in `shared.rs` to `messages`, session activity reads to `sessions`, and notice validation and delivery to `notices`. Leave shared serialization defaults at the core boundary until their field owners are reviewed. | `reaches`, `activity_mut` and `validate_notice` serve different decisions. Moving the file whole would give one domain all three responsibilities. A split needs an agreed owner for each operation and the same replay and public-name goldens. [Core boundary](../adr/0001-local-coordination.md) |

### Public interface

| Choice | Recommendation | Why |
| --- | --- | --- |
| Client calls | Make `ipc::client` the canonical home for calls, deadlines and errors. Keep the `client` entry for callers during migration. | The binary, MCP, setup and landing use these calls. `ipc::autostart` already belongs to the same transport. Migrate the frozen callers after qualification. |
| User installation | Put `user_install.rs` and its `detect` child under `install::user_install`. Preserve `user_install::detect::UserHome` until the binary and doctor callers migrate. | Install owns the user configuration layout. The CLI guide, doctor and swarm inspect it. Detection also supplies the same home abstraction to the installer. |
| Automatic checks | Move the worker and its children to `checks::auto_check`. Keep the command-validation operation reachable from the binary. | `cli/check.rs` calls `auto_check::refuse_secrets`. The daemon starts the worker. Timing and compiler output parsing change with the worker. [Automatic check decision](../adr/0030-automatic-checks-after-write-batches.md) |
| Between-step watcher | Put the watcher and its children under `hook::between_steps` when the CLI path is agreed. Preserve the mode, wake code and watch result that `cli/hook.rs` uses. | The binary selects this mode before ordinary hook handling. It imports `between_steps::MODE`, `watch` and `Watched`. The private turn-marker move works under either public path. |

### Frozen code

| Choice | Recommendation | Why and when |
| --- | --- | --- |
| Clock | Finish `src/time/clock.rs` first when delivery qualification releases its caller and the policy fixture can move. | `landing/follow/recovery.rs` calls `crate::clock::utc`. The planted time-dependency test names `clock` as a node. Move the node, all six prohibited imports and its time callers together. `local_day` and `zone` already live in `time/`. |
| Integration and landing | After qualification, put integration under `src/checks/integrate/` and landing under `src/checks/landing/`, with their existing entry files under `src/checks/`. Keep the gate and promotion authorities distinct. | The CLI and dispatch call these public modules. Promotion and follow-up already have children at the depth limit. Approve the destinations and a depth-compatible layout before moving either tree. [Delivery decision](../adr/0065-delivery-pipeline.md) |
| Remote transport | After qualification, put `remote.rs` under `git::remote`. Retain the old Rust path while its call sites migrate. | Peer publication uses Git refs. The frozen integration transport also calls `remote::permanent` to classify failures. [Remote awareness decision](../adr/0006-remote-awareness-through-git-refs.md) |
| Write journal | Move `journal.rs` to `ownership::journal` after the frozen catch-up caller can migrate. Keep the journal separate from the history of a landing. | `integrate/catch_up.rs` reads journal entries and writers. Ownership also uses those file versions to attribute lines. `landing/follow/journal.rs` records a different operation. |
| Rename adaptation | Move `rewrite.rs` to `checks::rewrite` in a qualified integration slice. Preserve `Notes` until the callers move. | `integrate.rs` exposes that type and calls `find` and `adapt`. Landing consumes the same notes. |
| Test output | Put `test_output.rs` in `checks::test_output` after integration can use the same public parser path as the CLI. | Integration names the output cap. Automatic checks and `cli/check.rs` use the parser. Keep the byte cap and test-result semantics together. |

The freeze also covers `src/swarm/hosts.rs`, `src/cli/live/**`, `src/process/**`, `src/hook/swarm.rs` and `crates/langspan-core/src/swarm/**`. Their current owners are settled. Keep the host table with the launcher, terminal rendering with the CLI, process cleanup in the process adapter, hook enrollment in the hook, and membership and replay in core. The next host slice can use these homes without relocating them. [Swarm decision](../adr/0063-start-a-crew-from-langspan.md)

Keep `.github`, delivery policy and policy scripts at their qualified paths. For later source moves, carry the dependency node, incoming permissions, coverage floor and public-item counts with their files. Rerun a forbidden import against the old and new paths. The earlier inventory names the script entry points, generated timing data and retained coverage measurements. [Repository script map](../architecture.md#repository-scripts)

### Retained assets

| Choice | Recommendation | Why and when |
| --- | --- | --- |
| Web dashboard | Retain `src/dashboard.rs`, `mobile.rs`, `redirect.rs`, `replay.rs` and the 14 embedded assets under the dashboard owner. Keep the web entry until the owner signs off each replacement. | The server still serves authenticated web and phone clients, demo scenes and replay. The terminal view alone cannot establish retirement for those consumers. [Dashboard operations](../usage/the-live-dashboard.md) |
| Terminal dashboard data | Preserve `dashboard/terminal.rs` and `dashboard/steps.rs` independently of the web retirement decision. Give the terminal snapshot reader and lane model a home under `person` when the frozen Live caller can migrate. | `terminal.rs` reads events and builds lanes. The TUI consumes them even if an owner retires a web route. |
| Installed task skills | Keep the registry and its size test with the installed skill bodies. Approve `cli::task_skills` as their eventual source owner and migrate registry, embeds and size checks in the same slice. | `task_skills.rs` embeds three Markdown files, exposes the renderer and feeds installation. The always-loaded skill has its own embed and byte budget. Keep its content and the installed paths. [Skill decision](../adr/0034-langspan-skill.md) |

## Find an adapter or binary module

Paths in this table are relative to `src/`. Combine the directory with each filename. Open the capability's `.rs` file or its `mod.rs` for its entry. For example, a native hook starts in `hook`, asks the core to decide through the client and daemon, and receives the reply after the store commits the events and receipt. A person reading the result starts in `cli/render.rs`. [Module layers and dependency direction](../architecture.md#module-map)

Cargo starts the binary in `main.rs` and the adapter library in `lib.rs`. Some binary command modules live under `cli/` through path declarations in `main.rs`. The remaining Rust files implement those entries, the library operations or their tests. For completeness, the inventory uses `git ls-files src crates/langspan-core/src`. The indexed `langspan graph map map1297 --depth 2` reported a truncated area list and partial coverage. Every path below comes from the tracked tree.

| Directory | Files | Owner | Placement |
| --- | --- | --- | --- |
| `.` | `auto_check.rs` | Automatic checks | Decision · Automatic checks |
| `.` | `between_steps.rs` | Hook watcher | Decision · Between-step watcher |
| `.` | `briefing.rs` | Peer briefing | Settled |
| `.` | `client.rs` | IPC client | Decision · Client calls |
| `.` | `clock.rs` | Time | Decision · Clock |
| `.` | `daemon.rs` | Coordinator daemon | Settled |
| `.` | `dashboard.rs` | Person-facing web dashboard | Decision · Web dashboard |
| `.` | `dispatch.rs` | Issue dispatch | Decision · Dispatch |
| `.` | `fs.rs` | Filesystem | Settled |
| `.` | `git.rs` | Git | Settled |
| `.` | `graph.rs` | Source index | Settled |
| `.` | `hook_workspace.rs` | Hook workspace resolution | Decision · Workspace resolution |
| `.` | `hook.rs` | Host hooks | Settled |
| `.` | `hosts.rs` | Host catalog | Settled |
| `.` | `ids.rs` | Identifiers | Settled |
| `.` | `install.rs` | Host installation | Settled |
| `.` | `integrate.rs` | Checks and integration | Decision · Integration and landing |
| `.` | `issue_areas.rs` | Work-mix policy | Decision · Issue areas |
| `.` | `journal.rs` | Line ownership | Decision · Write journal |
| `.` | `landing.rs` | Checks and landing | Decision · Integration and landing |
| `.` | `lib.rs` | Adapter library entry | Settled |
| `.` | `main.rs` | CLI binary entry | Settled |
| `.` | `mcp.rs` | MCP | Settled |
| `.` | `ownership.rs` | Line ownership | Settled |
| `.` | `process.rs` | Child processes | Settled |
| `.` | `protocol.rs` | Wire protocol | Settled |
| `.` | `refactor.rs` | Coordinated refactoring | Settled |
| `.` | `regions.rs` | Source regions | Settled |
| `.` | `remote.rs` | Git remote awareness | Decision · Remote transport |
| `.` | `rewrite.rs` | Checks and rename adaptation | Decision · Rename adaptation |
| `.` | `shell.rs` | Shell commands | Settled |
| `.` | `store.rs` | SQLite event store | Settled |
| `.` | `swarm.rs` | Swarm launcher | Settled |
| `.` | `task_skills.rs` | CLI skill installation | Decision · Installed task skills |
| `.` | `test_output.rs` | Check output | Decision · Test output |
| `.` | `text.rs` | Text | Settled |
| `.` | `time.rs` | Time | Settled |
| `.` | `tmux.rs` | Terminal multiplexer | Settled |
| `.` | `usage.rs` | Usage accounting | Decision · Transcript reader |
| `.` | `user_install.rs` | Host installation | Decision · User installation |
| `auto_check` | `build_errors.rs`, `timing.rs` | Automatic checks | Decision · Automatic checks |
| `between_steps` | `session.rs` | Hook watcher | Decision · Between-step watcher |
| `between_steps` | `watch_turn.rs` | Hook watcher | Unambiguous (moved) |
| `briefing` | `blame.rs`, `closing.rs`, `context.rs`, `contracts.rs`, `inflight.rs`, `limited.rs`, `output.rs`, `preview.rs`, `recent.rs`, `render.rs` | Peer briefing | Settled |
| `briefing` | `since.rs`, `trail.rs`, `typed.rs`, `worktree.rs` | Peer briefing | Settled |
| `briefing/render` | `messages.rs`, `placement.rs`, `tasks.rs` | Peer briefing | Settled |
| `checks` | `definitions.rs`, `mod.rs` | Check findings | Settled |
| `cli` | `check.rs`, `conformance.rs`, `demo.rs`, `dispatch.rs`, `dispatch_attempts.rs`, `doctor.rs`, `ember.rs`, `exit_signals.rs`, `flags.rs`, `help.rs` | CLI | Settled |
| `cli` | `hook.rs`, `land.rs`, `live.rs`, `local.rs`, `mod.rs`, `options.rs`, `refactor.rs`, `render.rs`, `replay.rs`, `request.rs` | CLI | Settled |
| `cli` | `review.rs`, `run.rs`, `serve.rs`, `setup.rs`, `skill.rs`, `swarm.rs`, `task.rs`, `wake.rs` | CLI | Settled |
| `cli/conformance` | `reference.rs`, `tests.rs` | CLI | Settled |
| `cli/doctor` | `in_use.rs`, `stale_copy.rs` | CLI | Settled |
| `cli/live` | `chart.rs`, `draw.rs`, `lanes.rs`, `logo.rs`, `palette.rs`, `start.rs`, `swarm.rs`, `term.rs`, `tests.rs`, `theme.rs` | CLI | Settled |
| `cli/live` | `value.rs`, `value_detail.rs` | CLI | Settled |
| `cli/render` | `decisions.rs`, `examples.rs`, `graph.rs`, `intents.rs`, `landing.rs`, `messages.rs`, `recaps.rs`, `remote.rs`, `state.rs`, `task.rs` | CLI | Settled |
| `cli/render` | `wake.rs`, `workspaces.rs` | CLI | Settled |
| `cli/review` | `git_delta.rs`, `render.rs`, `store.rs` | CLI | Settled |
| `cli/run` | `option_matrix.rs`, `option_table.rs` | CLI | Settled |
| `cli/setup` | `brand.rs`, `dashboard_offer.rs`, `guide.rs`, `hermes_guide.rs`, `inline.rs`, `native.rs`, `pace.rs`, `plan.rs`, `repo_create.rs`, `repo_inspect.rs` | CLI | Settled |
| `cli/setup` | `repo_tests.rs`, `repository.rs` | CLI | Settled |
| `client` | `setup_connection.rs` | Guided setup | Decision · Connection evidence |
| `daemon` | `connection.rs`, `endpoint.rs`, `example_lookup.rs`, `index_queries.rs`, `index_worker.rs`, `plan_query.rs`, `prepare.rs`, `refusals.rs`, `remote_worker.rs`, `report_worker.rs` | Coordinator daemon | Settled |
| `daemon` | `repository.rs`, `request_id.rs`, `scan_worker.rs`, `seen.rs`, `subscriptions.rs`, `symbol_message.rs`, `typed_mentions.rs`, `wake_worker.rs`, `websocket.rs`, `workspace_reader.rs` | Coordinator daemon | Settled |
| `daemon/index_queries` | `brief.rs`, `frame_tests.rs`, `inflight.rs`, `inflight_tests.rs`, `rename_callers.rs` | Coordinator daemon | Settled |
| `daemon/subscriptions` | `queue_full_tests.rs`, `relay.rs` | Coordinator daemon | Settled |
| `daemon/unix` | `capability_tests.rs`, `event_paging_tests.rs`, `frame_tests.rs`, `liveness_tests.rs`, `registration_tests.rs`, `retire_tests.rs` | Coordinator daemon | Settled |
| `daemon/websocket` | `tokens.rs` | Coordinator daemon | Settled |
| `dashboard` | `mobile.rs`, `redirect.rs`, `replay.rs` | Person-facing web dashboard | Decision · Web dashboard |
| `dashboard` | `steps.rs`, `terminal.rs` | Person-facing terminal data | Decision · Terminal dashboard data |
| `dispatch` | `failures.rs`, `host.rs`, `worker_commit_channel.rs`, `worker_commit_evidence.rs`, `worker_commit_native.rs`, `worker_commit_policy.rs`, `worker_commit_publisher.rs`, `worker_commit_safety.rs` | Issue dispatch | Decision · Dispatch |
| `dispatch/worker_commit_publisher` | `receipts.rs` | Issue dispatch | Decision · Dispatch |
| `fs` | `file_state.rs`, `identity.rs`, `input.rs`, `local.rs`, `settings_file.rs` | Filesystem | Settled |
| `git` | `landing_policy.rs`, `observer.rs`, `ref_lock.rs`, `sha1.rs` | Git | Settled |
| `graph` | `compact.rs`, `head.rs`, `index_file.rs`, `query.rs`, `write.rs` | Source index | Settled |
| `hook` | `admit.rs`, `antigravity.rs`, `briefing_text.rs`, `claude_code.rs`, `code_briefing_text.rs`, `codex.rs`, `cursor.rs`, `decision_hold.rs`, `deny.rs`, `example_offer.rs` | Host hooks | Settled |
| `hook` | `gemini_removed.rs`, `git_trouble.rs`, `held_once.rs`, `hermes.rs`, `lifecycle.rs`, `main_moved.rs`, `message_output.rs`, `observe.rs`, `placed_briefing.rs`, `prompt.rs` | Host hooks | Settled |
| `hook` | `push_route.rs`, `reads.rs`, `rename_hold.rs`, `search_context.rs`, `shell_hooks.rs`, `shell_overwrite.rs`, `spool.rs`, `swarm.rs`, `tool_call.rs`, `usage.rs` | Host hooks | Settled |
| `hook` | `wait.rs`, `wip_limit.rs`, `workspace.rs` | Host hooks | Settled |
| `hook_workspace` | `deadline.rs` | Hook workspace resolution | Decision · Workspace resolution |
| `hook/hermes` | `state.rs` | Host hooks | Settled |
| `hook/tool_call` | `edit_mark.rs` | Host hooks | Settled |
| `hosts` | `home.rs`, `port.rs`, `tool_names.rs`, `vendor.rs`, `wake.rs` | Host catalog | Settled |
| `ids` | `registration.rs`, `sha256.rs` | Identifiers | Settled |
| `install` | `binary_version.rs`, `guidance.rs`, `hermes_profile.rs`, `plan.rs`, `service.rs`, `settings.rs` | Host installation | Settled |
| `integrate` | `catch_up.rs`, `pick.rs`, `ship.rs`, `transport.rs` | Checks and integration | Decision · Integration and landing |
| `ipc` | `autostart.rs`, `mod.rs` | IPC | Settled |
| `landing` | `baseline.rs`, `batch.rs`, `checkout.rs`, `deferred.rs`, `follow.rs`, `full_result.rs`, `gate.rs`, `gate_log.rs`, `hold.rs`, `line.rs` | Checks and landing | Decision · Integration and landing |
| `landing` | `promote.rs`, `quarantine.rs`, `submission.rs`, `turn.rs` | Checks and landing | Decision · Integration and landing |
| `landing/follow` | `journal.rs`, `model_tests.rs`, `monitor.rs`, `obligation_tests.rs`, `push.rs`, `recovery.rs`, `recovery_tests.rs` | Checks and landing | Decision · Integration and landing |
| `landing/promote` | `admission.rs`, `assessment.rs`, `diagnostic.rs`, `merge_back_gate.rs`, `merge_method.rs`, `postsubmit.rs`, `queue.rs`, `reconcile.rs`, `repair.rs`, `resume.rs` | Checks and landing | Decision · Integration and landing |
| `landing/promote` | `squash_base.rs`, `supersession.rs` | Checks and landing | Decision · Integration and landing |
| `landing/submission` | `batch_run.rs`, `owner.rs`, `reviewed.rs` | Checks and landing | Decision · Integration and landing |
| `mcp` | `activity.rs`, `args.rs`, `channel.rs`, `doctor.rs`, `frame.rs`, `subscribe.rs`, `tool_list.rs` | MCP | Settled |
| `ownership` | `adopt.rs`, `attribution.rs`, `commit.rs`, `commit_diff.rs`, `commit_mine.rs`, `commit_notice.rs`, `formatter.rs`, `git_hook.rs`, `lines.rs`, `liveness.rs` | Line ownership | Settled |
| `ownership` | `overwrites.rs`, `reformat.rs`, `reverts.rs`, `rewrite_hold.rs`, `shell_credit.rs`, `status_mine.rs`, `trail.rs`, `uncommitted.rs`, `worktree.rs` | Line ownership | Settled |
| `ownership/commit_mine` | `hook_tests.rs` | Line ownership | Settled |
| `person` | `briefing_stats.rs`, `collisions.rs`, `count.rs`, `diagnostics.rs`, `git_trouble.rs`, `mod.rs`, `notify.rs`, `report.rs`, `status_line.rs`, `today.rs` | Person-facing reports | Settled |
| `person` | `tokens.rs` | Person-facing reports | Settled |
| `person` | `usage_report.rs` | Person-facing usage report | Unambiguous (moved) |
| `process` | `bounded.rs`, `demo_daemon.rs`, `group.rs`, `replay.rs`, `terminal.rs` | Child processes | Settled |
| `protocol` | `subscribe.rs` | Wire protocol | Settled |
| `refactor` | `parameter.rs`, `plan.rs`, `recipe.rs`, `relocate.rs` | Coordinated refactoring | Settled |
| `regions` | `breaks.rs`, `line_diff.rs`, `line_keys.rs`, `patch.rs` | Source regions | Settled |
| `shell` | `formatters.rs`, `git_commands.rs`, `git_push.rs`, `git_trouble.rs`, `parse.rs`, `sender.rs`, `snapshot.rs` | Shell commands | Settled |
| `store` | `chain.rs`, `collisions.rs`, `event_reader.rs`, `fixture_gate.rs`, `git_trouble.rs`, `messages.rs`, `paging.rs`, `reads.rs`, `rebuild.rs`, `replay.rs` | SQLite event store | Settled |
| `store` | `report_reader.rs`, `retention.rs`, `scan.rs`, `sql.rs`, `usage.rs` | SQLite event store | Settled |
| `swarm` | `codex_hooks.rs`, `hosts.rs`, `stop.rs` | Swarm launcher | Settled |
| `task_skills/tests` | `size.rs` | CLI skill installation | Decision · Installed task skills |
| `text` | `bounded_line.rs`, `limited.rs`, `redact.rs`, `signature.rs`, `source_tokens.rs` | Text | Settled |
| `time` | `local_day.rs`, `zone.rs` | Time | Settled |
| `tmux` | `handoff.rs` | Terminal multiplexer | Settled |
| `usage` | `turn.rs` | Usage accounting | Decision · Transcript reader |
| `user_install` | `detect.rs` | Host installation | Decision · User installation |
| `value` | `dora.rs`, `github.rs`, `history.rs`, `log.rs`, `mod.rs`, `queue.rs`, `ranking.rs`, `windows.rs`, `wip.rs` | Value reporting | Decision · Value |
| `value` | `gh.rs` | GitHub access | Decision · GitHub operations |
| `value` | `policy.rs` | Work-mix policy | Decision · Issue areas |

## Find a pure-core module

Paths in this table are relative to `crates/langspan-core/src/`. Callers use the names exported by `lib.rs`. A command enters through `decide` and an event changes state through `apply`. A shared name such as `dashboard`, `remote` or `swarm` has a different responsibility in core. It describes state, decides or projects a result. The corresponding adapter owns effects. [Pure-core contract](../adr/0001-local-coordination.md#decision) · [Root-name and import checks](../../crates/langspan-core/tests/architecture.rs)

| Directory | Files | Owner | Placement |
| --- | --- | --- | --- |
| `.` | `admission.rs`, `conflict.rs`, `keys.rs`, `lines.rs`, `policy.rs`, `rename_holds.rs`, `write_check.rs` | Admission and source ownership | Settled |
| `.` | `anchors.rs`, `briefing.rs`, `briefing_stats.rs`, `decisions.rs`, `examples.rs`, `history.rs`, `inflight_budget.rs`, `notices.rs`, `rank.rs`, `recall.rs` | Briefing and semantic awareness | Settled |
| `.` | `recent.rs`, `since.rs`, `trail.rs` | Briefing and semantic awareness | Settled |
| `.` | `authority.rs`, `command.rs`, `error_code.rs`, `event.rs`, `ids.rs`, `lib.rs`, `outcome.rs`, `route.rs`, `state.rs`, `validate.rs` | Decision, routing and replay | Settled |
| `.` | `checks.rs`, `classes.rs`, `collisions.rs`, `flaky.rs`, `git_trouble.rs` | Checks and delivery | Settled |
| `.` | `count.rs`, `dashboard.rs`, `refusal_outcome.rs`, `report.rs`, `status.rs`, `status_line.rs`, `today.rs` | Person-facing projections | Settled |
| `.` | `intent_overlaps.rs`, `observation.rs`, `refused.rs`, `replying.rs`, `sessions.rs`, `typed_parts.rs`, `workspaces.rs` | Workspaces and session activity | Settled |
| `.` | `ledger.rs`, `swarm.rs` | Swarm membership and tasks | Settled |
| `.` | `message_symbol.rs`, `messages.rs`, `push.rs`, `subscription.rs`, `wake.rs` | Messages and notifications | Settled |
| `.` | `plan.rs` | Planned work | Settled |
| `.` | `records.rs`, `usage.rs` | Hook records and token accounting | Settled |
| `.` | `reservations.rs` | Repository number allocation | Settled |
| `.` | `remote.rs` | Remote coordination | Settled |
| `.` | `shared.rs` | Shared core operations | Decision · Shared core operations |
| `briefing` | `contracts.rs`, `delivery.rs`, `same_task.rs`, `typed.rs` | Briefing and semantic awareness | Settled |
| `checks` | `report.rs`, `turn_queue.rs` | Checks and delivery | Settled |
| `messages` | `output.rs` | Messages and notifications | Settled |
| `sessions` | `adoptable.rs`, `process.rs` | Workspaces and session activity | Settled |
| `swarm` | `add.rs`, `end.rs`, `notices.rs`, `rebind.rs` | Swarm membership and tasks | Settled |

## Embedded assets and compatibility paths

All 19 non-Rust files under the two roots have build-time or runtime consumers. The Git tree contains no generated output or retained measurement among them. Retaining dashboard source for a supported route is a product choice. The replay captures and benchmark results that establish evidence live elsewhere.

| Source directory | Files | Owner and placement |
| --- | --- | --- |
| `src/dashboard` | `dashboard.html`, `dashboard-demo.js` | Web dashboard. The server embeds the page and demo scenes. Retain for the web decision. |
| `src/dashboard` | `dashboard-live.js`, `dashboard-live-view.js`, `dashboard-live-view.css` | Web dashboard. Retain for Live. |
| `src/dashboard` | `dashboard-moments.js`, `dashboard-moments-view.js`, `dashboard-moments.css` | Web dashboard. Retain for Moments. |
| `src/dashboard` | `dashboard-replay.js`, `dashboard-replay-view.js`, `dashboard-replay.css` | Web dashboard. Retain for replay. |
| `src/dashboard` | `dashboard-value.js`, `dashboard-value-view.js`, `dashboard-value.css` | Web dashboard. Retain for Value. |
| `src/install` | `guidance.md` | Installation. Settled next to the guidance renderer that embeds the managed block. |
| `src` | `skill.md` | CLI skill. Retain the source used by `cli/skill.rs` and the skill-size check. Revisit colocation when the owner releases the asset path. |
| `src/task_skills` | `land.md`, `recover.md`, `shared-commit.md` | CLI skill installation. Retain all three with the registry decision. |

The compatibility block in `src/lib.rs` exposes three old public paths. Keep `recent` and `since` for `cli/request.rs`. The binary cannot name their private `briefing` parent. Keep `commit` for `cli/local.rs` and `landing/gate.rs` until those callers use `ownership::commit` and the public path can retire. Choose a narrow public briefing entry before retiring either recap alias.

The private imports have named users, too. The hook reads through `file_state` and `input`. The issue-area cache writes through `local`. MCP reads `tool_names`, installation imports `vendor`, automatic checks use `registration` and Git observation uses `sha256`. Remove each private alias after its last caller imports from `fs`, `hosts` or `ids` directly. The separate `setup_connection` import serves the guide, hook and MCP until the connection-evidence decision lands.
