# Architecture decisions

Each record states a decision's context, the decision and its consequences.
Take the next free number for a new record (`langspan reserve SESSION adr`,
[ADR 0044](0044-reserved-numbers.md)) and add it here;
`tests/adr_numbers.rs` checks that every record has a number of its own and
is listed below. A file whose title starts `# Moved:` only points to a
record's new number and isn't listed.

Keep earlier links and moved records when a decision changes. A dated
amendment records what changed and when to revisit it. Update the index when
a later decision supersedes an entry or a moved link breaks.

## Current delivery decision

[ADR 0065](0065-delivery-pipeline.md) decides how this repository lands,
verifies, promotes and releases a change. The
[development process](../development-process.md#integration) applies it.

Amended 7 December 2026. ADR 0065
[supersedes named clauses](0065-delivery-pipeline.md#earlier-clauses-superseded-in-this-repository)
of ADRs 0007, 0024, 0046, 0054, 0058, 0060 and 0061. Those records are
history for delivery. Each one's status starts `Superseded for delivery by:`
and names the clauses ADR 0065 replaced and those that still stand.
`tests/adr_numbers.rs` checks that this section's first paragraph links one
record, that no other line of the index calls a different record the current
delivery decision, and that the record linked isn't superseded for delivery.

## Records

- [ADR 0001](0001-local-coordination.md): First local coordination implementation
- [ADR 0002](0002-claude-code-adapter.md): Claude Code hook adapter
- [ADR 0003](0003-native-coordination-observation.md): Native coordination and local observations
- [ADR 0004](0004-automatic-peer-briefing.md): Automatic peer briefing
- [ADR 0005](0005-source-versions-and-stale-writes.md): Source versions and stale writes
- [ADR 0006](0006-remote-awareness-through-git-refs.md): Cross-machine awareness through the repository's Git remote
- [ADR 0007](0007-check-evidence-integration-and-landing.md): Check evidence, combined checks and landing (delivery clauses superseded by ADR 0065)
- [ADR 0008](0008-derived-source-index.md): A derived source index and interface-change notices
- [ADR 0009](0009-agent-messages-and-handoff.md): Messages between sessions, and handoff
- [ADR 0010](0010-user-level-install.md): User-level install and MCP registration
- [ADR 0011](0011-shell-writes.md): Shell writes
- [ADR 0012](0012-region-admission.md): Region admission within one file
- [ADR 0013](0013-dashboard.md): A loopback dashboard
- [ADR 0014](0014-observation-spool.md): Observations kept while the coordinator is unreachable
- [ADR 0015](0015-version-tolerance.md): Mixed versions: what an older or newer build must still read
- [ADR 0016](0016-hosted-service-features-out-of-scope.md): Hosted-service features are out of scope
- [ADR 0017](0017-large-coordination-features-wait-for-measurement.md): Large coordination features wait for measurement
- [ADR 0018](0018-other-hosts-after-launch.md): Other hosts and host guidance files come after launch
- [ADR 0019](0019-person-facing-surfaces-and-usage-accounting.md): Person-facing surfaces and usage accounting wait
- [ADR 0020](0020-source-graph-depth-after-launch.md): Source-graph depth beyond four languages and one hop waits
- [ADR 0021](0021-no-badge-in-pull-requests.md): No badge in pull requests
- [ADR 0022](0022-a-conflicted-file-is-refused-once.md): A file in conflict is refused at most once
- [ADR 0023](0023-messages-presence-and-session-continuity-after-launch.md): Richer messages, presence, wake and session continuity wait
- [ADR 0024](0024-write-check-and-landing-depth-beyond-the-launch-bar.md): Write, check and branch workflow beyond the launch bar (delivery clauses superseded by ADR 0065)
- [ADR 0025](0025-distribution-lifecycle-and-store-beyond-the-first-release.md): Distribution, lifecycle and store features beyond the first release
- [ADR 0026](0026-commit-guard-and-commit-mine.md): Commit guard and `commit --mine`
- [ADR 0027](0027-turn-and-batch-events.md): The end of a reply, the end of a tool batch, and Codex's first edit
- [ADR 0028](0028-line-ownership.md): Lines another session wrote, protected from an unread write
- [ADR 0029](0029-break-alerts-at-write-time.md): Break alerts at write time, with argument counts (superseded in part by ADR 0067)
- [ADR 0030](0030-automatic-checks-after-write-batches.md): Automatic checks after a session's writes
- [ADR 0031](0031-releases.md): Releases: versions, archives and what proves where they came from
- [ADR 0032](0032-cursor-adapter.md): Cursor hook adapter (removed)
- [ADR 0033](0033-gemini-cli-adapter.md): Gemini CLI as a third host
- [ADR 0034](0034-langspan-skill.md): The LangSpan skill
- [ADR 0035](0035-antigravity-adapter.md): Antigravity as a fifth host
- [ADR 0036](0036-coordination-policies.md): A coordination policy for each kind of refusal
- [ADR 0037](0037-protocol-capabilities.md): Named protocol capabilities instead of one version per feature
- [ADR 0038](0038-store-rollback.md): Rolling back a build, and the compatibility policy
- [ADR 0039](0039-caller-authority.md): What authority each command needs
- [ADR 0040](0040-one-command-setup.md): One command to set up, a login service and an on-demand coordinator
- [ADR 0041](0041-cross-machine-messages.md): Messages to sessions on other machines
- [ADR 0042](0042-semantic-layer.md): The semantic layer: deterministic awareness of how changes relate
- [ADR 0043](0043-coordination-protocol.md): The LangSpan coordination protocol, version 1
- [ADR 0044](0044-reserved-numbers.md): Reserved numbers
- [ADR 0045](0045-dashboard-value-view.md): The dashboard's Value view and its data sources
- [ADR 0046](0046-shared-checkout-by-default.md): The shared checkout is the default mode (delivery clauses superseded by ADR 0065)
- [ADR 0047](0047-coordinating-planned-work.md): Coordinating planned work, not only edits in progress
- [ADR 0048](0048-push-a-message-into-an-open-session.md): Push a message into an open session
- [ADR 0049](0049-wake-an-agent-for-an-untaken-message.md): Start an agent for a message nobody has taken
- [ADR 0053](0053-hermes-agent-adapter.md): The Hermes agent as a hooked host (removed)
- [ADR 0054](0054-landing-gate-declared-in-the-repository.md): The landing gate is declared in the repository (delivery clauses superseded by ADR 0065; promotion removed)
- [ADR 0055](0055-windows.md): Native Windows: a named-pipe transport and Win32 calls in one crate
- [ADR 0057](0057-open-core-and-an-optional-team-layer.md): The open core, and room for an optional team layer
- [ADR 0058](0058-a-release-pull-request-carries-its-fixtures.md): A release pull request carries its own fixtures (delivery clauses superseded by ADR 0065)
- [ADR 0059](0059-dispatch-agents-from-an-issue-queue.md): Dispatch agents from an issue queue (removed; superseded by ADR 0063)
- [ADR 0060](0060-land-throughput-under-a-fat-gate.md): Queue ready landings and batch current waiters (delivery clauses superseded by ADR 0065)
- [ADR 0061](0061-land-gate-matches-ci-full-lane.md): Verification before and after a trunk push (delivery clauses superseded by ADR 0065)
- [ADR 0062](0062-codex-worker-commit-permission.md): Workspace permission for unattended Codex worker commits (removed)
- [ADR 0063](0063-start-a-crew-from-langspan.md): Start a swarm of agents from LangSpan
- [ADR 0064](0064-block-code-comments-in-favor-of-checks.md): Block code comments in favor of checks
- [ADR 0065](0065-delivery-pipeline.md): Deliver each change through a bounded trunk gate and verified promotion (promotion removed)
- [ADR 0066](0066-grok-build-native-hooks.md): Grok Build's native hooks
- [ADR 0067](0067-block-direct-dependents-of-a-held-exported-symbol.md): Block a write to a direct dependent of a held exported symbol
