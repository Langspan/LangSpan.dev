# Roadmap

Updated 26 November 2026. This is an index of what LangSpan still has to
build. Each capability is a GitHub issue labeled `roadmap`, and the issue is
its specification: the problem it solves, what exists today, the behavior to
build, the acceptance criteria that make it done, an example, the outcome and
the limits, and the decision that governs it (a launch track and the ADR,
which says what is planned, what waits and what would change the decision).
The full list is the [roadmap issues](https://github.com/Langspan/LangSpan.dev/issues?q=label%3Aroadmap).
Pick the next issue from the [campaign order](plans/operating-state.md).
What belongs in the open core and what is left open for
an optional team layer is fixed in
[ADR 0057](adr/0057-open-core-and-an-optional-team-layer.md); check a new
capability against it.

Items carry an ID, grouped by area (A to J below); each issue carries the
matching `area:` label. The ADRs refer to capabilities by these IDs. The A
to J index is generated from the open `roadmap` issues on demand
(`bash scripts/gate-checks.sh gen-docs --roadmap`, in
[`tools/gate-checks`](../tools/gate-checks/src/cmd/gen_docs/roadmap.rs)), so a
pull request doesn't edit it: one that finishes a capability says
"Fixes #N", and closing the issue drops its line at the next regeneration;
a new item is a new issue. A line's text is the issue's `**Index.**`
paragraph, so a change of status goes there. One that changes a decision
updates the issue and the ADR. A capability that is complete has no line here; its
behavior is in the [usage guide](usage.md) and its evidence in
[implementation status](IMPLEMENTATION_STATUS.md). Names marked "proposed" in
an issue do not exist yet; an implementation may choose better ones and
updates the issue.

A capability counts as done when it has an implementation, a repeatable
acceptance case and retained results. Native-agent scenarios are completed as
native runs; source fixtures and hand-issued CLI calls prove narrower
properties. Team scenarios are completed across two developers and machines,
including unrelated work and failed runs. Performance claims need
measurements taken the same way for every arm: correct integrated
completion, elapsed time, human intervention, unnecessary denials,
stale-write misses and coverage, alongside hook latency. Every run is kept,
including failures and timeouts.

**Decision** in each issue names the launch track or the ADR that governs it:
*planned* (decided, waiting for someone to build it), *not now* (the ADR names
what would bring it forward), or *not building*.

## Launch bar

The launch hosts are Claude Code, Codex and Cursor, with Antigravity as the
Google host ([ADR 0035](adr/0035-antigravity-adapter.md)). Gemini CLI support
was removed (#246, [ADR 0033](adr/0033-gemini-cli-adapter.md)). Every track
below is built and tested on `main`; what each still needs before it counts
as done is in its row.

| Track | Rows | Status |
| --- | --- | --- |
| L1. Line protection without a recorded read: a per-session journal of written lines; a write that changes another live session's recent lines is refused unless that session read them since | B4 | Built ([ADR 0028](adr/0028-line-ownership.md)) for edit tools, Cursor `Write` and parsed shell writes on the Claude Code, Codex and Cursor shell tools. Shell writes, `NotebookEdit` and Codex add, delete and move are not located (any line may change); a `cat > path` heredoc is a parsed shell write ([ADR 0011](adr/0011-shell-writes.md#a-heredoc-that-rewrites-a-file)). Not yet observed on a host |
| L2. Codex reads, Stop and SessionEnd | A3 | Built: Stop and SessionEnd registered; Codex reports no reads, so a first patch records a `snapshot` version instead ([ADR 0027](adr/0027-turn-and-batch-events.md)). Observed on a real Codex on 26 November 2026 ([evidence](evidence/codex-turn-events/README.md)): Stop released the open admission, SessionEnd ended the session, and a stale patch after a peer's change was refused once and its retry admitted. A Codex subagent's tool event is not yet observed |
| L3. Claude Code Stop, StopFailure, SubagentStop and PostToolBatch hooks | A2 | Done: observed on Claude Code 2.1.330 ([ADR 0027](adr/0027-turn-and-batch-events.md)). Quota and usage detection from StopFailure is J11 |
| L4. Shared-checkout commit guard and commit of only this session's hunks | B6, B7 | Built ([ADR 0026](adr/0026-commit-guard-and-commit-mine.md)); observed with real Claude Code sessions, and `commit --mine` with a real Codex session ([evidence](evidence/codex-real-host/README.md)). The guard and `commit --mine` are tested with Codex and Cursor events; the guard is not yet observed on those hosts |
| L5. Interface-break alerts at write time, with the lines to fix and the argument count | B9, B10 | Built for Claude Code and Codex writes and quoted-heredoc shell writes, for argument counts, renames and removals, including those made in another worktree of the repository, committed or not, until the commit reaches the writer's branch ([ADR 0029](adr/0029-break-alerts-at-write-time.md)); observed once on Claude Code. Not yet observed on Codex; Cursor waits for a captured write input |
| L6. Checks after write batches, run detached and reported in the next briefing | F1 | Built, off by default, with failures classified against each session's baseline ([ADR 0030](adr/0030-automatic-checks-after-write-batches.md)). Not yet observed on a host |
| L7. Landing depth: a bounded queue for the push turn, hunk-level conflict reports, and following renames that landed | F5 | Built ([ADR 0007](adr/0007-check-evidence-integration-and-landing.md)), with F5's identifier renames, opt-in `--adapt-renames` and opt-in `--rebase`. Not yet called by an agent on a host: a Claude Code and a Codex session landing on one target is still to be retained |
| L8. Release pipeline: versioned releases with prebuilt binaries for the supported platforms | I6 | Done: each release ships archives for four macOS and Linux targets with `SHA256SUMS`, SBOMs and provenance ([ADR 0031](adr/0031-releases.md)) |
| L9. Cursor adapter: hooks and MCP registration | A4 | Built ([ADR 0032](adr/0032-cursor-adapter.md)); CLI hooks verified on cursor-agent 2026.12.01-2cce722 ([capture fixtures](../fixtures/cursor-cli-2026.12.01-2cce722/README.md)). The Cursor editor is not yet verified |
| L10. Gemini CLI adapter: hooks and MCP registration | A6 | Dropped: Gemini CLI support removed (#246, [ADR 0033](adr/0033-gemini-cli-adapter.md)) |

Windows is not in L8 ([ADR 0025](adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md)). Releases also ship through npm (`npx langspan`), Homebrew and a Claude Code plugin marketplace; the [install guide](install.md) covers each.

<!-- generated by scripts/gen-docs.py --roadmap from the open `roadmap` issues on 3 December 2026; change an issue, not this list -->

## A. Hosts and hook events

- [Identify successful Codex Bash calls before delivering mid-turn news](https://github.com/Langspan/LangSpan.dev/issues/1046): Native Codex CLI 0.172.0 and 0.173.0 supplied identical Bash hook payloads for exit 0 and 2. Pending news survived failure in 0.173.0. Success-specific delivery still needs a supported hook signal.

<!-- end generated -->

## Not building: hosted-service features

LangSpan is local and has no server ([ADR 0016](adr/0016-hosted-service-features-out-of-scope.md)). These capabilities need one,
so they are not built: E8 (people messaging agents from a hosted dashboard),
F10 (a GitHub App's checks and comments), G2 (accounts, workspaces, roles,
seats), G3 (channels, uploads, email, a REST API, OAuth, analytics), G4
(prompts matched to code by meaning), G5 (real-time leases across machines),
H7 (streaks, badges, leaderboards), H11 and H12 (browser onboarding and a
hosted dashboard's editor detection), and I9 (login, upgrades, sharing a
repository through a service).

## Design choices that stay

LangSpan stays a headless CLI and MCP tool with an optional local page, with
its own implementation. Native permissions stay authoritative. Related remote
work is advisory. Publication and landing remain explicit actions, and stored
facts carry their uncertainty.
