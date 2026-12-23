# Module ownership for issue 1297

The owner settled the engineering destinations on 6 December 2026. The dashboard retirement scope remains with the owner.

| Placement at the start of this slice | Rust files | Result |
| --- | ---: | --- |
| Settled | 372 | Keep the current home. |
| Unambiguous | 2 | Both moves are complete. |
| Reviewed | 91 | 13 delegated choices, seven frozen destinations and one customer decision. |
| Total | 465 | 390 adapter and binary files, 75 pure-core files. |

The baseline is trunk `151484f3`. Trunk still had the same source paths at `614553ef`. The inventory shows the paths after the two moves. Count one tracked `.rs` file per placement, including crate roots and test modules. Inline modules belong to their enclosing file. The 19 assets have a separate inventory. The earlier path map records the 85 top-level files at `46bbe84b`. This baseline has 41, including `skill.md`. [Original path map and script consumers](https://github.com/Langspan/LangSpan.dev/blob/ec8efe244246926a98da42ac850889fc5759a5db/docs/architecture.md#path-map) · [Issue 1297](https://github.com/Langspan/LangSpan.dev/issues/1297)

## Unambiguous move plan

1. Move `src/usage/report.rs` to `src/person/usage_report.rs`. The table reads an outcome and the owner's prices. It has no transcript-reading responsibility. Keep the existing `usage::print` entry used by `cli/render.rs`. The new module is crate-private. [Usage surfaces and accounting](../adr/0019-person-facing-surfaces-and-usage-accounting.md)
2. Move `src/hook_workspace/watch_turn.rs` to `src/between_steps/watch_turn.rs`. The hook records a prompt or stop. The watcher takes the polling lock and reads the boundary. Both callers now name the watcher. Workspace resolution keeps its deadline and registration logic. [Watcher lifetime](../usage/automatic-peer-briefings.md#when-the-watcher-exits)

Each implementation moved byte for byte. Each has its own dependency node. Planting `use crate::mcp::serve;` in each implementation produced a cycle failure before and after the move. The usage table's public-item baseline followed the file. The watcher role permits the hook and watcher to reach the turn marker. Nine focused tests passed, including the CLI price-file case and all five watcher lifetime cases. [Usage command test](../../tests/usage_hook.rs) · [Watcher lifetime tests](../../tests/between_steps/lifetime.rs)

## Decisions of 6 December 2026

The owner delegated the technical choices, approved seven destinations subject to the existing freezes, and retained the customer decision about dashboard retirement. The inventory below describes the starting tree. A destination in this table records ownership. Each implementation commit moves its callers and dependency checks with it.

### Adopted engineering choices

| Capability | Owner and scope | Contract or constraint |
| --- | --- | --- |
| Dispatch | Keep `dispatch` as the application that starts workers, admits queue work and publishes results. | The CLI requests dispatch through this entry. |
| Issue areas | Put the bounded issue-area cache and work-mix policy in `work_mix::{issue_areas,policy}`. | Value writes the cache, the hook reads it and dispatch reads policy. Report formatting stays with Value. |
| Value | Put the report and queue projection in `person::value`. | The TUI and HTTP read the same report. The private landing imports retire at Q1. |
| GitHub operations | Extract executable lookup, bounded command execution and repository identification to `git::github`. | Value owns its opt-in setting, credentials-free reporting, refresh cache, pagination and errors presented by the report. Move dispatch to the adapter. Remove any private forwarding used by frozen promotion callers as part of their Q1 migration. |
| Connection evidence | Put `setup_connection` under `install`. | Setup starts an attempt. Only a new hook session and matching MCP receipt complete it. |
| Workspace resolution | Keep `hook_workspace` and its deadline as the resolver for host adapters, the watcher and swarm preflight. | Hook session entry stays in `hook::workspace`. |
| Transcript reader | Keep `usage::read_new` and turn offsets in `usage`. | Hooks and integration callers read turns. The person-facing table already lives under `person`. |
| Shared core operations | Give reachability and sent outcomes to `messages`, session activity reads to `sessions`, notice validation and delivery to `notices`. | Keep serde defaults, the single decide/apply pair, crate-root public names and replay vectors. |
| Client calls | Put transport calls, deadlines and errors in `ipc::client`. | Migrate binary, MCP and setup callers. Migrate frozen delivery and host imports when released. |
| User installation | Put configuration planning and detection under `install::user_install`. | Move binary, doctor and swarm callers of `detect::UserHome` together with their type. |
| Automatic checks | Put the worker, timing and build-error parser in `checks::auto_check`. | The daemon starts the worker and the CLI calls its command validator. |
| Between-step watcher | Put the watcher and children in `hook::between_steps`. | Preserve CLI mode, wake code, watch result, lifetime tests and the distinct turn-marker dependency node. |
| Installed task skills | Give the registry, embeds and size tests to `cli::task_skills`. | Keep shipped bytes and installed paths. Move with the trusted size check when its hard-coded source path can change. |

On 7 December 2026 the layout ratchet began failing a top-level module that the module map's table doesn't place in its layer, as a namespace or in the Holds cell of the namespace it will move into. A `namespace` row alone no longer admits a new top-level module. The table now lists `tmux`, `refactor` and `swarm`, and `cli` holds `task_skills`.

The dependency checker's role parser accepts two or three components (`MAX_DEPTH = 3`). It distinguishes `hook::between_steps::watch_turn` from `hook::between_steps`. The trusted size check reads `src/cli/task_skills.rs` and resolves its embeds from that directory. The watcher move and the installed-registry move are complete. [Dependency checker](../../tools/gate-checks/src/rules/common.rs) · [Installed skill size check](../../tools/gate-checks/src/cmd/skill_size.rs)

Dispatch, `work_mix` and `hook::wip_limit` were removed on 23 December 2026; their rows here are history.

### What moved in this branch

Six commits relocate setup receipts, the reusable GitHub operations, automatic checks, work mix, Value and the core operations. Dispatch, workspace resolution and the transcript reader already occupy their adopted homes. The public core names and replay vectors still have their original independent tests. The 24 functions moved into `messages/reach.rs`, `sessions/activity.rs` and `notices/delivery.rs` have the same bodies.

`src/checks/landing/deferred.rs` already imports `person::value::{Queue, RanLanding}`, and `src/lib.rs` no longer carries a root `value` import. One compatibility forward still serves delivery: remove the three forwarded GitHub operations (`find`, `repository`, `run`) from `person::value::gh` after `checks/landing/full_result.rs` and `checks/landing/promote.rs` use `git::github`. The TUI and HTTP report callers already use `person::value`.

All delegated moves are complete. User installation moved to `install::user_install` on 7 December 2026, with its binary, doctor, setup, swarm and daemon callers. The test that plants `install → install::user_install` still fails the check, as does an import of `daemon` from the new node. The IPC client moved to `ipc::client` the same day, with its binary, MCP, setup and other unfrozen callers and the integration tests. The test that plants `ipc::client → fs::settings_file` still fails the check. The remaining callers migrated to `ipc::client`, and `src/lib.rs` no longer carries a crate-root `client` alias. On 8 December 2026, the installed task-skill registry moved to `cli::task_skills` and the between-step watcher moved to `hook::between_steps`.

### Frozen destinations

Each remaining row waits for the coordinator's Q1 handoff described below. Where a separate host or policy freeze also applies, its owner must release that caller or fixture for the same move.

| Capability | Destination | Handoff work |
| --- | --- | --- |
| Clock | `time::clock` | Done on 7 December 2026. The recovery caller, time callers, dependency node and all six prohibited-import checks moved together. |
| Integration and landing | `checks::integrate`, `checks::landing` | Use the Q1 recovery checks and a depth-compatible layout. Keep the gate and promotion authorities distinct. |
| Remote transport | `git::remote` | Move integration's permanent-failure classifier and peer publication callers together. |
| Write journal | `ownership::journal` | Move the catch-up reader and ownership callers. Landing follow-up has its own journal. |
| Rename adaptation | `checks::rewrite` | Move integration's `find`, `adapt` and exposed `Notes` type with the landing consumers. |
| Test output | `checks::test_output` | Migrate the integration byte cap, CLI and automatic-check parser together. |
| Terminal dashboard data | `person::terminal`, `person::steps` | Also wait for the #1152 Live/swarm caller freeze to lift. Keep snapshot, lane and activity behavior through any web retirement. |

The #1152 host implementation, Live children, swarm hook and pure-core swarm children stay with their feature owner. Process cleanup stays in the process adapter. Workflow and delivery-policy scripts stay at their qualified paths.

### Q1 handoff evidence

1. **Campaign reconciliation is complete.** Preserve the stopped campaign's unresolved effects, interventions and budget (41 of 50 runs spent). On a new baseline, attach the same reconciliation and identify the candidate it accompanies. This requires no new hosted run.
2. **Local recovery is complete on `e552257b`.** The lead recorded 87 first-attempt passes including the composed and lost-reply cases. On `35f05915`, run the relevant recovery cases and the ordinary accepted landing → snapshot → PR → enqueue → terminal follower case. Retain receipts showing automatic follow-up, one effect per obligation, original deadlines and no lost obligations.
3. **Only the configured macOS full pass is missing on `e552257b`.** The #1305 break-alert case passed only on retry. The lead ran the configured verifier with the required tools on `35f05915`. It exited 100 at 03:50 UTC on 7 December. The hook-capacity retry, documentation tool count and remote ref-lock cases failed all three attempts (shards 2, 3 and 5 in `drill/proof-35f05915/`). This run cannot supply receipt 3. A clean configured pass on that exact commit could serve with receipts 1 and 2 for that commit. If repairs produce another tree, bind all three receipts to its SHA.

During each trial pin the candidate, follower and supervisor binaries, restart paths and trusted policy. The coordinator hands Q1 over automatically with all three receipts bound to one repaired baseline. Hosted qualification and the five genuine eligible production heads remain separate. Q1 moves four process sites and five sleep sites and removes the two integration/rewrite debt edges. Keep the recovery cases through those moves. Verify the migrated delivery version before E1 removes the remaining allowances. E1 closes the bounded migration and #1161. The other #1159 objectives remain separate. [Handoff amendment](https://github.com/Langspan/LangSpan.dev/issues/1159#issuecomment-7457535741)

### Customer decision

Retain the supported dashboard routes and fourteen embedded assets pending the owner's browser, phone and benchmark Replay decision. The table identifies the TUI replacements, the shared readers and the cost of each remaining operation. [Dashboard retirement](dashboard-retirement.md)

## Decisions of 13 December 2026

The owner decided to replace every browser and legacy terminal UI with one TUI rooted at `src/tui.rs` and `src/tui/` in the `interface` layer. Because the new TUI builds behind its CLI entry switch before the web dashboard (`src/dashboard.rs` and `src/dashboard/`) is deleted, `scripts/ratchets/src-top-level.tsv` carries a temporary +1 exception (`30` to `31` for `src_top_level_modules` and `namespace_rows`). Deleting `dashboard` in the UI-retirement slice restores both ceilings to `30` via `ratchets --tighten scripts/ratchets/src-top-level.tsv` and removes the temporary exception note.

On 23 December 2026 the new TUI and the last of `dashboard` were removed in favour of the CLI and the hosts' status lines, so both ceilings are now `29` and the exception note is gone.

## Adapter and binary inventory at the original baseline

Paths in this historical table are relative to `src/`. The decisions and branch summary above give each new home. Combine the directory with each filename. Open the capability's `.rs` file or its `mod.rs` for its entry. For example, a native hook starts in `hook`, asks the core to decide through the client and daemon, and receives the reply after the store commits the events and receipt. A person reading the result starts in `cli/render.rs`. [Module layers and dependency direction](../architecture.md#module-map)

Cargo starts the binary in `main.rs` and the adapter library in `lib.rs`. Some binary command modules live under `cli/` through path declarations in `main.rs`. The remaining Rust files implement those entries, the library operations or their tests. For completeness, the inventory uses `git ls-files src crates/langspan-core/src`. The indexed `langspan graph map map1297 --depth 2` reported a truncated area list and partial coverage. Every path below comes from the tracked tree.

| Directory | Files | Owner | Placement |
| --- | --- | --- | --- |
| `.` | `auto_check.rs` | Automatic checks | Decision · Automatic checks |
| `.` | `between_steps.rs` | Hook watcher | Decision · Between-step watcher |
| `.` | `briefing.rs` | Peer briefing | Settled |
| `.` | `client.rs` | IPC client | Decision · Client calls (moved) |
| `.` | `clock.rs` | Time | Decision · Clock (moved) |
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
| `.` | `user_install.rs` | Host installation | Decision · User installation (moved) |
| `auto_check` | `build_errors.rs`, `timing.rs` | Automatic checks | Decision · Automatic checks |
| `between_steps` | `session.rs` | Hook watcher | Decision · Between-step watcher |
| `between_steps` | `watch_turn.rs` | Hook watcher | Unambiguous (moved) |
| `briefing` | `blame.rs`, `closing.rs`, `context.rs`, `contracts.rs`, `inflight.rs`, `limited.rs`, `output.rs`, `preview.rs`, `recent.rs`, `render.rs` | Peer briefing | Settled |
| `briefing` | `since.rs`, `trail.rs`, `typed.rs`, `worktree.rs` | Peer briefing | Settled |
| `briefing/render` | `messages.rs`, `placement.rs`, `tasks.rs` | Peer briefing | Settled |
| `checks` | `definitions.rs`, `mod.rs` | Check findings | Settled |
| `cli` | `check.rs`, `conformance.rs`, `demo.rs`, `dispatch.rs`, `dispatch_attempts.rs`, `doctor.rs`, `ember.rs`, `exit_signals.rs`, `flags.rs`, `help.rs` | CLI | Settled |
| `cli` | `hook.rs`, `land.rs`, `live.rs`, `local.rs`, `mod.rs`, `options.rs`, `refactor.rs`, `render.rs`, `replay.rs`, `request.rs` | CLI | Settled |
| `cli` | `ready.rs`, `review.rs`, `run.rs`, `serve.rs`, `setup.rs`, `skill.rs`, `swarm.rs`, `task.rs`, `wake.rs` | CLI | Settled |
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
| `hook` | `git_trouble.rs`, `held_once.rs`, `hermes.rs`, `lifecycle.rs`, `main_moved.rs`, `message_output.rs`, `observe.rs`, `placed_briefing.rs`, `prompt.rs` | Host hooks | Settled |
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
| `swarm` | `hosts.rs`, `requirements.rs`, `stop.rs` | Swarm launcher | Settled |
| `task_skills/tests` | `size.rs` | CLI skill installation | Decision · Installed task skills |
| `text` | `bounded_line.rs`, `limited.rs`, `redact.rs`, `signature.rs`, `source_tokens.rs` | Text | Settled |
| `time` | `local_day.rs`, `zone.rs` | Time | Settled |
| `tmux` | `handoff.rs` | Terminal multiplexer | Settled |
| `usage` | `turn.rs` | Usage accounting | Decision · Transcript reader |
| `user_install` | `detect.rs` | Host installation | Decision · User installation (moved) |
| `value` | `dora.rs`, `github.rs`, `history.rs`, `log.rs`, `mod.rs`, `queue.rs`, `ranking.rs`, `windows.rs`, `wip.rs` | Value reporting | Decision · Value |
| `value` | `gh.rs` | GitHub access | Decision · GitHub operations |
| `value` | `policy.rs` | Work-mix policy | Decision · Issue areas |

## Pure-core inventory at the original baseline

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

The private imports have named users, too. The hook reads through `file_state` and `input`. The issue-area cache writes through `local`. MCP reads `tool_names`, installation imports `vendor`, automatic checks use `registration` and Git observation uses `sha256`. Remove each private alias after its last caller imports from `fs`, `hosts` or `ids` directly. Setup, the hook and MCP now call `install::setup_connection` directly.
