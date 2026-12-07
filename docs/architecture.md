# Architecture and decisions at a glance

How LangSpan is built and which decision records shaped it. This page holds
the descriptive project context that used to sit in [AGENTS.md](../AGENTS.md);
the rules agents must follow stay there. For current verification, prefer
[implementation status](IMPLEMENTATION_STATUS.md); the history in the
[decisions](#decisions-by-milestone) section records what was true when each
milestone merged.

## Shape of the product

The implementation is a headless tool that fits existing agent sessions, with
CLI and MCP access and an optional UI. A solo developer with several agents is
a useful starting case; the broader product outcome is several developers
contributing to related work with their own agents. Awareness of uncommitted
and unpushed local work is a requirement; it does not prescribe a particular
shared transport.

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
against the core. An earlier build reads a later
build's store until it meets a record it doesn't know, then refuses with one
line naming the build needed; the
[compatibility policy](adr/0038-store-rollback.md#compatibility-policy) says
what each interface promises across builds.

The daemon answers only its owner's user, and every command is either
coordination or an owner grant, the commands that act with the owner's
authority beyond the coordination state, which it carries out only while
`"owner_grants": true` is in the owner's `config.json`
([ADR 0039](adr/0039-caller-authority.md)).

### Module map

The `langspan` crate is moving from flat top-level modules into namespaces,
grouped by capability, in four layers. A namespace may depend on namespaces in
lower layers. Within one layer it may depend only on the namespaces listed
below. `src/lib.rs` keeps one block per namespace, and
[`scripts/ratchets/namespaces.tsv`](../scripts/ratchets/namespaces.tsv) gives
each of today's modules its layer. The layout ratchet fails a top-level module
that this table doesn't place in that layer, as a namespace or in the Holds
cell of the namespace it will move into. An edge that breaks these rules is recorded
debt in that module's ratchet baseline
([ratchets](development-process.md#ratchets)). Move callers to each new home. Keep a forwarding path only for a named contract or a frozen caller, with its removal condition. [Module decisions and handoffs](plans/1297-module-map.md#decisions-of-6-december-2026)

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
| | `hook` | the hook pipeline and its host adapters: `claude_code`, `codex`, `cursor`, `antigravity`, `gemini_removed`, `hermes`, `between_steps`, `spool`, `wait` |
| | `refactor` | coordinated refactoring |
| | `swarm` | the swarm launcher |
| interface | `daemon` | the daemon |
| | `mcp` | the MCP adapter |
| | `cli` | the CLI, `demo`, `skill`, `task_skills` |

The graph export format lives in `graph::index_file`. Graph imports and token
transcripts both use the bounded line reader in `text`.

`install::user_install::detect` reads user MCP registrations and project hook
registrations from `install`. The host catalog owns directory overrides and
the removed-host diagnostic. Both startup paths get the daemon log location
from `ipc::client`. Hook planners read and replace bounded settings files through
`fs::settings_file`, which owns symlink checks, private temporary files and the
last content comparison before rename.

`ownership` identifies overwritten lines and assigns credit for overlapping
shell reformats. It reads writes from `journal` and asks `reformat` to
attribute a change. The journal owns stored entries and file versions.
`lines` locates edits and `reformat` compares tokens. Both work from inputs
supplied by their callers. They and the journal use line comparisons and keys
from `regions`. Session and subagent identity belongs to `ids`.

`ids` derives the admission and record request IDs for a waited tool call.
The store and hook read those IDs directly. The hook owns wait markers.
Git constructs Git commands and interprets the result. It may call
`process` for deadline enforcement, bounded output and child cleanup.

`adopt` asks `ownership` to find remaining work and credit adopted writes.
`briefing` asks it which proposed files still contain a session's changes
and which edits belong in a session trail. Only `ownership` reads the
journal for these decisions. `formatter` determines which files a command
can reach and renders the notice. It calls `ownership::rewrite_hold` to
identify live writers in reach and record whether this hold was shown.
Commit handling and host hooks stay outside the formatter's dependencies.

The shared hook calls `ownership::worktree` to locate edits, record writes,
check commit and formatter holds, and find work left for adoption. Ownership
reads the journal and compares lines. The hook calls `briefing::context` to
confirm recent changes, collect trail facts and render what changed while a
session was away. The hook interprets the host event and delivers the reply.
Its dependencies on both capabilities go through these operations.

`clock` owns both directions of civil-date conversion. `zone` uses that
calendar to interpret offset transitions, and `local_day` reads those offsets
to find midnight. Reports call the time utilities. Briefings, reports and
today share a byte budget and stopped-session wording from `text`.

`text::source_tokens` classifies paths and splits source bytes into per-line or
flat tokens for ownership and the graph index using only the standard library.
`text::signature::arity` takes a language and signature and returns optional
argument counts for index notices and combined-check findings. It uses the
`langspan-graph` parser and the `Arity` type and count limit from `langspan-core`.

The edges allowed within a layer are: `regions` to `text` and `ids`;
`hosts` to `regions`; `git`, `ipc`, `shell` and `install` to `fs`; `shell`,
`store` and `graph` to `git`; `install` to `ipc`; `briefing` to `ownership`;
`hook` to `ownership` and `briefing`; and `cli` to `daemon`. Only `daemon` may name `store` and `graph`, and only `cli`
may name `hook` and `daemon`. The binary starts `mcp`.
The hook pipeline may import its own module-role children through explicit
same-layer permissions. A host adapter in `hook` depends only on
the `hook` root, `hook_workspace`, `hosts`, `regions`, `ids`, `text` and `fs`.
The hook pipeline, between-step watcher and swarm preflight use `hook_workspace`
to resolve an installed hook for a working directory. The catalog's
`Vendor` supplies the session namespace and host capabilities. Each adapter
translates its native events into hook operations and replies. The shared
hook coordinates those operations and asks the catalog for host facts.
The dependency ratchet tracks existing adapter exceptions by module.

The binary supplies the doctor findings reader when it starts MCP. The CLI
and MCP use the same reader and the JSON form owned by `diagnostics`.
Setup and MCP tool selection read the hooked host list from `hosts`.
Neither interface library imports the other.

`src/regions/patch.rs` owns the V4A patch grammar. Both adapters pass patch
text to `patch_paths`, which validates the whole patch and returns its sorted,
distinct paths, including both ends of a move. After validation, `patch_edits`
returns update hunks for Hermes. Codex uses `unique_sections` to collect both
update hunks and whole-file contents for additions and deletions. The parser
depends only on the standard library and the region edit and hunk types.
Each adapter reads its host's tool input and resolves paths in the workspace.

### Path map

This inventory covers the 85 top-level files in `src/` and the 56 in
`scripts/` at trunk revision `46bbe84b`. Read each consumer citation at
that revision. The home column gives the target path. “Keep” means the
current path is its home.

An **entry** is a supported entry point for Cargo, a person, a workflow or
a gate. **Implementation** includes private helpers that those entries call.
An **asset** is data a program reads or embeds at runtime or build time.
**Generated** identifies output a tool writes. **Evidence** identifies a
retained measurement. Every file has a consumer.

#### Product source

The table records the original paths at `46bbe84b` and their intended homes. The December decisions update the dispatch, workspace-resolution, transcript and work-mix destinations. Delivery moves at the amended Q1 handoff. The dashboard and its 14 web assets await the retirement decision. [Module decisions and handoffs](plans/1297-module-map.md#decisions-of-6-december-2026)

| Current path | Home | Class | One consumer |
| --- | --- | --- | --- |
| `src/adopt.rs` | `src/ownership/adopt.rs` | implementation | `src/mcp.rs:641` |
| `src/auto_check.rs` | `src/checks/auto_check.rs` | implementation | `src/cli/check.rs:304` |
| `src/autostart.rs` | `src/ipc/autostart.rs` | implementation | `src/cli/live.rs:1008` |
| `src/between_steps.rs` | `src/hook/between_steps.rs` | implementation | `src/cli/hook.rs:45` |
| `src/binary_version.rs` | `src/install/binary_version.rs` | implementation | `src/daemon.rs:1360` |
| `src/breaks.rs` | `src/regions/breaks.rs` | implementation | `src/skill.rs:41` |
| `src/briefing.rs` | Keep | implementation | `src/hook.rs:43` |
| `src/briefing_stats.rs` | `src/person/briefing_stats.rs` | implementation | `src/mcp.rs:490` |
| `src/client.rs` | Moved to [`src/ipc/client.rs`](../src/ipc/client.rs) | implementation | `src/briefing_stats.rs:17` |
| `src/clock.rs` | `src/time/clock.rs` | implementation | `src/autostart.rs:345` |
| `src/collisions.rs` | `src/person/collisions.rs` | implementation | `src/cli/render.rs:622` |
| `src/count.rs` | `src/person/count.rs` | implementation | `src/dashboard.rs:11` |
| `src/daemon.rs` | Keep | implementation | `src/cli/serve.rs:65` |
| `src/dashboard-demo.js` | `src/person/dashboard/dashboard-demo.js` | asset | `src/dashboard.rs:46` |
| `src/dashboard-live-view.css` | `src/person/dashboard/dashboard-live-view.css` | asset | `src/dashboard.rs:63` |
| `src/dashboard-live-view.js` | `src/person/dashboard/dashboard-live-view.js` | asset | `src/dashboard.rs:62` |
| `src/dashboard-live.js` | `src/person/dashboard/dashboard-live.js` | asset | `src/dashboard.rs:61` |
| `src/dashboard-moments-view.js` | `src/person/dashboard/dashboard-moments-view.js` | asset | `src/dashboard.rs:65` |
| `src/dashboard-moments.css` | `src/person/dashboard/dashboard-moments.css` | asset | `src/dashboard.rs:66` |
| `src/dashboard-moments.js` | `src/person/dashboard/dashboard-moments.js` | asset | `src/dashboard.rs:64` |
| `src/dashboard-replay-view.js` | `src/person/dashboard/dashboard-replay-view.js` | asset | `src/dashboard.rs:68` |
| `src/dashboard-replay.css` | `src/person/dashboard/dashboard-replay.css` | asset | `src/dashboard.rs:69` |
| `src/dashboard-replay.js` | `src/person/dashboard/dashboard-replay.js` | asset | `src/dashboard.rs:67` |
| `src/dashboard-value-view.js` | `src/person/dashboard/dashboard-value-view.js` | asset | `src/dashboard.rs:71` |
| `src/dashboard-value.css` | `src/person/dashboard/dashboard-value.css` | asset | `src/dashboard.rs:72` |
| `src/dashboard-value.js` | `src/person/dashboard/dashboard-value.js` | asset | `src/dashboard.rs:70` |
| `src/dashboard.html` | `src/person/dashboard/dashboard.html` | asset | `src/dashboard.rs:43` |
| `src/dashboard.rs` | `src/person/dashboard.rs` | implementation | `src/cli/serve.rs:14` |
| `src/definitions.rs` | `src/checks/definitions.rs` | implementation | `src/landing.rs:706` |
| `src/demo.rs` | `src/cli/demo.rs` | implementation | `src/cli/mod.rs:27` |
| `src/diagnostics.rs` | `src/person/diagnostics.rs` | implementation | `src/mcp/doctor.rs:20` |
| `src/dispatch.rs` | Keep | implementation | `src/cli/run.rs:216` |
| `src/formatter.rs` | `src/ownership/formatter.rs` | implementation | `src/skill.rs:44` |
| `src/fs.rs` | Keep | implementation | `src/swarm.rs:98` |
| `src/git.rs` | Keep | implementation | `src/integrate.rs:18` |
| `src/git_trouble.rs` | `src/person/git_trouble.rs` | implementation | `src/cli/local.rs:242` |
| `src/graph.rs` | Keep | implementation | `src/daemon.rs:620` |
| `src/guidance.md` | `src/install/guidance.md` | asset | `src/guidance.rs:14` |
| `src/guidance.rs` | `src/install/guidance.rs` | implementation | `src/cli/setup.rs:331` |
| `src/hook.rs` | Keep | implementation | `src/refactor.rs:36` |
| `src/hook_workspace.rs` | Keep | implementation | `src/between_steps.rs:27` |
| `src/hosts.rs` | Keep | implementation | `src/autostart.rs:95` |
| `src/ids.rs` | Keep | implementation | `src/hook.rs:51` |
| `src/index_file.rs` | Moved to [`src/graph/index_file.rs`](../src/graph/index_file.rs) | implementation | `src/tokens.rs:18` |
| `src/install.rs` | Keep | implementation | `src/task_skills.rs:12` |
| `src/integrate.rs` | `src/checks/integrate.rs` | implementation | `src/rewrite.rs:11` |
| `src/issue_areas.rs` | `src/work_mix/issue_areas.rs` | implementation | `src/dispatch.rs:722` |
| `src/journal.rs` | `src/ownership/journal.rs` | implementation | `src/lines.rs:101` |
| `src/landing.rs` | `src/checks/landing.rs` | implementation | `src/dispatch.rs:522` |
| `src/lib.rs` | Keep | entry | `src/main.rs:32` |
| `src/lines.rs` | `src/ownership/lines.rs` | implementation | `src/ownership/worktree.rs:88` |
| `src/local_day.rs` | `src/time/local_day.rs` | implementation | `src/status_line.rs:126` |
| `src/main.rs` | Keep | entry | `tests/support/mod.rs:154` |
| `src/mcp.rs` | Keep | implementation | `src/cli/serve.rs:74` |
| `src/notify.rs` | `src/person/notify.rs` | implementation | `src/cli/local.rs:392` |
| `src/observer.rs` | `src/git/observer.rs` | implementation | `src/graph.rs:227` |
| `src/ownership.rs` | Keep | implementation | `src/hook.rs:54` |
| `src/process.rs` | Keep | implementation | `src/notify.rs:12` |
| `src/protocol.rs` | Keep | implementation | `src/briefing_stats.rs:18` |
| `src/refactor.rs` | Keep | implementation | `src/mcp/args.rs:674` |
| `src/reformat.rs` | `src/ownership/reformat.rs` | implementation | `src/ownership/shell_credit.rs:62` |
| `src/regions.rs` | Keep | implementation | `src/hook.rs:106` |
| `src/remote.rs` | `src/git/remote.rs` | implementation | `src/integrate/transport.rs:118` |
| `src/report.rs` | `src/person/report.rs` | implementation | `src/mcp.rs:1289` |
| `src/rewrite.rs` | `src/checks/rewrite.rs` | implementation | `src/integrate.rs:248` |
| `src/service.rs` | `src/install/service.rs` | implementation | `src/cli/doctor.rs:766` |
| `src/settings_file.rs` | Moved to [`src/fs/settings_file.rs`](../src/fs/settings_file.rs) | implementation | `src/task_skills.rs:101` |
| `src/sha1.rs` | `src/git/sha1.rs` | implementation | `src/observer.rs:787` |
| `src/shell.rs` | Keep | implementation | `src/journal.rs:34` |
| `src/skill.md` | `src/cli/skill.md` | asset | `src/skill.rs:20` |
| `src/skill.rs` | `src/cli/skill.rs` | implementation | `src/task_skills.rs:247` |
| `src/spool.rs` | `src/hook/spool.rs` | implementation | `src/hook/tool_call.rs:74` |
| `src/status_line.rs` | `src/person/status_line.rs` | implementation | `src/cli/local.rs:192` |
| `src/store.rs` | Keep | implementation | `src/collisions.rs:105` |
| `src/swarm.rs` | Keep | implementation | `src/cli/live.rs:105` |
| `src/task_skills.rs` | `src/cli/task_skills.rs` | implementation | `src/cli/setup.rs:850` |
| `src/test_output.rs` | `src/checks/test_output.rs` | implementation | `src/integrate.rs:1276` |
| `src/text.rs` | Keep | implementation | `src/collisions.rs:7` |
| `src/tmux.rs` | Keep | implementation | `src/main.rs:32` |
| `src/today.rs` | `src/person/today.rs` | implementation | `src/tokens.rs:20` |
| `src/tokens.rs` | `src/person/tokens.rs` | implementation | `src/value/mod.rs:27` |
| `src/usage.rs` | Keep | implementation | `src/tokens.rs:19` |
| `src/user_install.rs` | Moved to [`src/install/user_install.rs`](../src/install/user_install.rs) | implementation | `src/service.rs:11` |
| `src/wait.rs` | `src/hook/wait.rs` | implementation | `src/hook/admit.rs:73` |
| `src/zone.rs` | `src/time/zone.rs` | implementation | `src/tokens.rs:20` |

#### Repository scripts

Keep the commands at the paths their callers use. Qualification freezes
`.github/workflows/`, `.langspan/`, `scripts/verify-promotion.sh` and
`scripts/land-gate.sh`. Defer relocating the scripts and inputs those
callers select, including helpers they load from the same directory.
The table places private helpers with the check, CI job or release step
that uses them. Keep a documented command at its supported path. The
dashboard browser check waits on the dashboard retirement decision.
The type of each file follows how its consumer uses it. For example, the
shard planner reads generated timing rows, and the coverage check compares
each source file against its retained coverage measurement.

| Current path | Home | Class | One consumer |
| --- | --- | --- | --- |
| `scripts/advisory-ignores.py` | `scripts/ci/advisory-ignores.py` | implementation | `scripts/check.sh:167` |
| `scripts/capture-codex.sh` | Keep | entry | `docs/adr/0027-turn-and-batch-events.md:228` |
| `scripts/capture-cursor.sh` | Keep | entry | `docs/adr/0032-cursor-adapter.md:110` |
| `scripts/check.sh` | Keep | entry | `.github/workflows/check.yml:238` |
| `scripts/ci-cache-prune.sh` | Keep | entry | `.github/workflows/check.yml:280` |
| `scripts/ci-cache-size.sh` | `scripts/ci/ci-cache-size.sh` | implementation | `scripts/ci-cache-prune.sh:33` |
| `scripts/ci-changes.sh` | Keep | entry | `.github/workflows/bench.yml:67` |
| `scripts/ci-failed-tests.sh` | `scripts/ci/ci-failed-tests.sh` | implementation | `scripts/ci-main-red.py:261` |
| `scripts/ci-fast-targets.sh` | `scripts/ci/ci-fast-targets.sh` | implementation | `scripts/check.sh:197` |
| `scripts/ci-main-red.py` | Keep | entry | `.github/workflows/check.yml:826` |
| `scripts/ci-shard-results.sh` | Keep | entry | `.github/workflows/check.yml:487` |
| `scripts/ci-shards.py` | `scripts/ci/ci-shards.py` | implementation | `scripts/test-foreign-home.sh:105` |
| `scripts/ci-step-times.sh` | Keep | entry | `docs/evidence/ci/pipeline.md:10` |
| `scripts/ci-test-times.tsv` | `scripts/ci/ci-test-times.tsv` | generated | `scripts/ci-shards.py:46` |
| `scripts/ci-trunk-sync.py` | Keep | entry | `.github/workflows/trunk-sync.yml:25` |
| `scripts/cla.py` | Keep | entry | `.github/workflows/cla.yml:98` |
| `scripts/claims.py` | Keep | entry | `docs/engineering.md:19` |
| `scripts/content-blocklist.txt` | `scripts/content/content-blocklist.txt` | asset | `scripts/content-check.py:44` |
| `scripts/content-check.py` | Keep | entry | `.github/workflows/content.yml:41` |
| `scripts/coverage-baseline.tsv` | `scripts/coverage/coverage-baseline.tsv` | evidence | `scripts/coverage-report.py:43` |
| `scripts/coverage-report.py` | `scripts/coverage/coverage-report.py` | implementation | `scripts/coverage.sh:93` |
| `scripts/coverage.sh` | Keep | entry | `.github/workflows/coverage.yml:51` |
| `scripts/dashboard-browser-check.mjs` | Keep | entry | `docs/usage/the-live-dashboard.md:493` |
| `scripts/demo-two-developers.sh` | Keep | entry | `.github/workflows/release.yml:398` |
| `scripts/doc-read-set.py` | `scripts/landing/doc-read-set.py` | implementation | `scripts/land-tier1.py:91` |
| `scripts/evidence-report.py` | Keep | entry | `docs/usage/person-touches-per-merged-change.md:16` |
| `scripts/experiment-ledger.py` | Keep | entry | `.agents/skills/performance-engineering/SKILL.md:53` |
| `scripts/factory-intake.py` | Keep | entry | `docs/factory/README.md:9` |
| `scripts/fixed-sleeps.py` | Keep | entry | `.github/workflows/check.yml:227` |
| `scripts/fixed-sleeps.tsv` | `scripts/fixed-sleeps/fixed-sleeps.tsv` | asset | `scripts/fixed-sleeps.py:25` |
| `scripts/flaky-tests.py` | Keep | entry | `.github/workflows/check.yml:242` |
| `scripts/frozen-decision-oracle.sh` | Keep | entry | `.github/workflows/decision-oracle.yml:37` |
| `scripts/gate-tests.sh` | `scripts/landing/gate-tests.sh` | implementation | `scripts/land-gate.sh:73` |
| `scripts/gen-docs.py` | Keep | entry | `scripts/land-tier1.py:14` |
| `scripts/github-drift.py` | Keep | entry | `docs/development-process.md:665` |
| `scripts/golden-stores.sh` | `scripts/release/golden-stores.sh` | implementation | `scripts/release-fixtures.sh:95` |
| `scripts/homebrew-formula.sh` | Keep | entry | `.github/workflows/release.yml:774` |
| `scripts/install-ci-tools.sh` | Keep | entry | `.github/workflows/bench.yml:98` |
| `scripts/install.sh` | Keep | entry | `.github/workflows/release.yml:525` |
| `scripts/knowledge-check.py` | Keep | entry | `scripts/land-tier1.py:15` |
| `scripts/land-gate.sh` | Keep | entry | `.langspan/land.json:8` |
| `scripts/land-precheck.py` | Keep | entry | `docs/development-process.md:160` |
| `scripts/land-tier1.py` | `scripts/landing/land-tier1.py` | implementation | `scripts/land-gate.sh:31` |
| `scripts/measure-ci.sh` | Keep | entry | `docs/development-process.md:429` |
| `scripts/model-refs.py` | Keep | entry | `scripts/land-tier1.py:21` |
| `scripts/queue-receipts.py` | `scripts/promotion/queue-receipts.py` | implementation | `scripts/watch-merge-queue.py:10` |
| `scripts/ratchets.py` | Keep | entry | `scripts/land-tier1.py:19` |
| `scripts/release-fixtures.sh` | Keep | entry | `.github/workflows/release.yml:130` |
| `scripts/skill-size.py` | Keep | entry | `scripts/land-tier1.py:22` |
| `scripts/slow-tests.py` | Keep | entry | `.github/workflows/check.yml:441` |
| `scripts/test-foreign-home.sh` | `scripts/ci/test-foreign-home.sh` | implementation | `scripts/check.sh:140` |
| `scripts/test-integrity.py` | Keep | entry | `scripts/verify-promotion.sh:14` |
| `scripts/trunk-hold.py` | Keep | entry | `.github/workflows/check.yml:860` |
| `scripts/verify-promotion.sh` | Keep | entry | `.langspan/promotion.json:20` |
| `scripts/watch-merge-queue.py` | Keep | entry | `.github/workflows/trunk-hold-watch.yml:40` |
| `scripts/wire-fields.py` | `scripts/release/wire-fields.py` | implementation | `scripts/release-fixtures.sh:64` |

## Decisions by milestone

Moved unchanged in substance from AGENTS.md on 26 November 2026. Later
evidence supersedes some of the pending items; [implementation
status](IMPLEMENTATION_STATUS.md) and the
[detailed product reference](reference-overview.md#current-availability) hold
the current state.

- The M2 Claude Code adapter covers Edit and Write
  ([ADR 0002](adr/0002-claude-code-adapter.md)).
- M3 added shared typed hook identities, a Codex `apply_patch` adapter,
  linked-worktree registration, Linux process observations, a bounded Git
  observer, and an MCP tool, `langspan_changes`.
  [ADR 0003](adr/0003-native-coordination-observation.md) records these
  choices and their limits.
- [ADR 0004](adr/0004-automatic-peer-briefing.md) adds automatic peer
  briefings: session-start and prompt hooks register each session and place
  bounded, relevant peer work in the model's context, also available as
  `langspan brief` and the MCP tool `langspan_brief`.
- [ADR 0005](adr/0005-source-versions-and-stale-writes.md) records source
  comparisons: stale edits are refused once per changed version, while
  unrecorded versions can proceed.
- [ADR 0022](adr/0022-a-conflicted-file-is-refused-once.md) is the exception
  for a write that replaces a whole file: a file on disk that the session
  has no recorded version of is refused once as `stale_base`, and the retry
  is admitted. A missing file, and a call that does not mark the path, are
  unchanged.
- [ADR 0006](adr/0006-remote-awareness-through-git-refs.md) adds opt-in
  cross-machine awareness through LangSpan-owned refs on the Git remote.
- [ADR 0007](adr/0007-check-evidence-integration-and-landing.md) binds checks
  to exact trees and lands only on current evidence.
- [ADR 0008](adr/0008-derived-source-index.md) adds a derived, name-matching
  source index with interface-change notices.
- [ADR 0033](adr/0033-gemini-cli-adapter.md) adds a Gemini CLI adapter built
  from Gemini CLI 0.70.0's documentation and source; its removal is tracked in
  [#246](https://github.com/Langspan/LangSpan.dev/issues/246).

When M3 and M4 merged, the record of pending acceptance read:

- The Codex fixtures were source-derived against an unverified alpha-host
  contract; mixed-host and linked-worktree acceptance was pending,
  independently of unit tests and CI. A real Codex run on 25 November 2026
  has since been recorded ([Codex real-host
  evidence](evidence/codex-real-host/README.md)).
- Briefing delivery was observed on Claude Code only, with Codex delivery
  awaiting the owner's hook-trust approval.
- Claude completed-Read capture had native evidence; LangSpan's own
  stale-denial path still needed live host verification.
- Hosted remotes and two-machine runs were unverified.
- Checks, landing and source-index use still needed native-agent evidence.
- Gemini CLI fixtures were source-derived, and live Gemini acceptance was
  pending.

## The first useful result

The immediate work is to verify Claude Code and Codex together in one checkout
and in linked worktrees, including conflicts, unrelated work, ordinary
permission behavior, post observations and bypass edits. Retain actual
native-host evidence; parser fixtures and manually issued CLI calls establish
narrower results. The product benchmark starts alongside this work.

The broader product proof is two developers' existing agents coordinating
across machines without their owners relaying context. Shared facts must
reach the receiving agent before it chooses the relevant edit, with an
observable change in approach. A successful status query alone does not
establish that outcome. The [mission](mission.md#what-success-means) defines
the measures.
