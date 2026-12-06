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
each of today's modules its layer. An edge that breaks these rules is recorded
debt in that module's ratchet baseline
([ratchets](development-process.md#ratchets)). A module that has moved keeps
its old path as a re-export in the compatibility block at the end of
`src/lib.rs` until its importers are repointed.

| Layer | Namespace | Holds |
| --- | --- | --- |
| utility | `text` | text helpers, redaction, source tokens and signature arity |
| | `ids` | ids, `sha256`, `registration` |
| | `time` | `clock`, `local_day`, `zone` |
| | `protocol` | the wire protocol and page budgets |
| | `regions` | `regions`, `breaks` |
| | `hosts` | the host catalog and the hook's port types: `vendor`, `tool_names`, the hosts' session namespaces (`SOURCE`), `HOST_DIRS` and the watcher's limits |
| infrastructure | `fs` | `local`, `file_state`, `input`, `settings_file` |
| | `git` | `git`, `sha1`, `observer`, `remote` |
| | `process` | child processes |
| | `ipc` | `client`, `autostart` |
| | `store` | the SQLite event store |
| | `graph` | the source index: `graph`, `index_file` |
| | `shell` | shell command parsing and snapshots |
| | `install` | `install`, install detection (`user_install::detect`), `user_install`, `guidance`, `service`, `binary_version` |
| application | `ownership` | `journal`, `lines`, `reformat`, `formatter`, `adopt`, `commit` |
| | `checks` | `integrate`, `landing`, `rewrite`, `auto_check`, `test_output`, `definitions` |
| | `briefing` | the briefing and its render: `since`, `recent`, `trail` |
| | `person` | `today`, `count`, `report`, `status_line`, `notify`, `dashboard` |
| | `hook` | the hook pipeline and its host adapters: `claude_code`, `codex`, `cursor`, `antigravity`, `gemini_removed`, `hermes`, `between_steps`, `spool`, `wait` |
| interface | `daemon` | the daemon |
| | `mcp` | the MCP adapter |
| | `cli` | the CLI, `demo`, `skill` |

`user_install::detect` reads user MCP registrations and project hook
registrations from `install`. The host catalog owns directory overrides and
the removed-host diagnostic. Both startup paths get the daemon log location
from `client`. Hook planners read and replace bounded settings files through
`settings_file`, which owns symlink checks, private temporary files and the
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
A host adapter in `hook` depends only on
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
