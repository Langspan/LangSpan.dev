# ADR 0024: Write, check and branch workflow beyond the launch bar

**Status:** Superseded for delivery by: [ADR 0065](0065-delivery-pipeline.md#earlier-clauses-superseded-in-this-repository),
4 December 2026, in part: the rule in row F8 that a promotion waits for every
check reported on its head. The other rows stand. Row F8's `promote` was removed
on 23 December 2026
([ADR 0054](0054-landing-gate-declared-in-the-repository.md#promotion-removed-23-december-2026)).
Not now. Decided 25 November 2026.

## Context

The launch bar ([roadmap](../roadmap.md)) takes these write
and landing gaps: line protection without a recorded read (L1), the commit
guard and commit of only this session's hunks (L4), checks after write
batches (L6), and landing depth: a queue, hunk-level conflicts and adapting
to renames that landed (L7). The capability review of 25 November 2026 lists
further Missing and Partial rows in the same area.

## Decision

| Row | Capability | LangSpan today | Decision and reason |
| --- | --- | --- | --- |
| B5 | A write set for scripts, loops and variables before they run | Literal forms decided before; others compared after ([ADR 0011](0011-shell-writes.md)) | Not now. A command's writes cannot be known before it runs in general; L1's line journal narrows the after-the-fact case. A heredoc that rewrites a named file (`cat > path <<'EOF'`) is not in this row: its target is literal, and it is a planned fix in ADR 0011. Variables in part, built 28 November 2026 when the owner took up issue #24: a variable assigned a literal path earlier in the same command line is read as that path ([ADR 0011](0011-shell-writes.md#a-variable-given-a-literal-path)). Built 29 November 2026 (issue #24): a `for` loop over literal words is read as each pass's literal form, and after a script the tool result names another live session's recent lines it replaced ([ADR 0011](0011-shell-writes.md#after-a-script-the-lines-it-replaced)). A script's writes stay unknown before it runs |
| B8 | A Git pre-commit hook against in-flight collisions | None | Built 28 November 2026 when the owner took up issue #27: `langspan git-hook install --apply` adds a `pre-commit` hook that holds a commit once when its staged lines are a live session's, and fails open. It is installed only on request, and refuses to replace a hook LangSpan did not write. The real-host run (a terminal commit while a Claude Code session has uncommitted lines) is still to be retained |
| B21 | Compare-and-swap on expected file hashes over MCP | Leases from `langspan_admit` and `langspan_complete` | Built on 28 November 2026 (issue #37): `langspan_admit` takes `expected` versions and answers `stale_base` once with the current version; `langspan_complete` takes `written` versions. Advisory: the host writes the file. A hookless host run is pending |
| B25 | Opt-in continuous fast-forward of the checkout | None | Not now. It changes the owner's working tree on a timer |
| B26 | `check_collisions`: an agent-called check before a write, per symbol, with the kind of change, author and freshness (added by the second review) | `langspan_admit` and `langspan_status` say whether a path is held; briefings carry peers' recent changes | Built on 26 November 2026 (issue #39), when the owner took it up for hosts without hooks ([ADR 0018](0018-other-hosts-after-launch.md)): `langspan check-write` and MCP `langspan_check_write` report per path the holder, other sessions' recent journaled lines and whether it is stale, and per symbol a peer's recent signature change, removal or body lines with session, age and intents, matched by name ([ADR 0042](0042-semantic-layer.md)). Read-only: it records and refuses nothing. On the hooked hosts the hook still checks every write. Removed on 24 December 2026 (0.71.0): every supported host has hooks, and `langspan_admit` refuses a stale write where this only advised |
| B27 | `status --mine`: this session's uncommitted written lines (added by the second review) | Built (issue #40): `langspan status --mine` and MCP `langspan_my_changes` list this session's files and hunks with the attribution of `commit --mine`, read-only ([ADR 0026](0026-commit-guard-and-commit-mine.md), section 3) | Built after launch as the first candidate; a real-host run is pending |
| F2 | Flaky-test learning shared with the team | None | Built on 25 November 2026, local to each machine: tests that flip on unchanged code are learned from reruns of quick failing automatic checks and from repeated `check run`s, and a failure of one is labeled in the briefing ([ADR 0030](0030-automatic-checks-after-write-batches.md)). Sharing the list with teammates is not built: it would widen the remote payload of ADR 0006. No real-host run yet |
| F3 | Dependents' tests run after an interface change, and the change graded | None | Built on 25 November 2026 (issue #71): an automatic check can carry the owner's wider command, run whole on the same tree after the regular one when a session's writes changed an indexed export that other files mention, graded `kept` or `broke` and told to the sessions on the mentioning files ([ADR 0030](0030-automatic-checks-after-write-batches.md)). Tests are not chosen from the index. No real-host run yet |
| F5 (rebase only) | Rebase onto the target when landing | Merge by default ([ADR 0007](0007-check-evidence-integration-and-landing.md)) | Built on 26 November 2026 (issue #72), ahead of the condition below, when the owner took it up: opt-in `land --rebase` and MCP `rebase` replay the branch's commits in the object database, check only the final tree, list each rewritten commit, stop at a conflicting intermediate commit, and push only a fast-forward. Merge stays the default. No real-host run yet |
| F5 (identifier renames) | Rewrite a landing's uses of an identifier another landing renamed | File renames that landed are followed and reported (L7, `src/landing.rs`) | Built on 26 November 2026 (issue #72): renames the target made in one file with the same body are reported with the branch's uses (`identifier_renames`); opt-in `--adapt-renames` rewrites those uses in one new commit on top of the branch only when ADR 0007's certainty rules hold, and lands it only on its own passing check. The reason given before still limits it: names are matched, not resolved, so the check of the adapted tree is required. No real-host run yet |
| F8 | Trunk mode, `branches`, `promote` to one pull request | `langspan land` puts commits on the integration branch ([ADR 0054](0054-landing-gate-declared-in-the-repository.md)) | Amended 4 December 2026 for snapshot promotion and Tier 2. `promote` built 29 November 2026 when the owner took it up (issue #727): one pull request from the integration branch to the default branch, listing what landed since the last promotion merged, merged with `--merge` only once every check on its head passed, never pushed ([ADR 0054](0054-landing-gate-declared-in-the-repository.md#promotion)). Trunk mode and `branches` stay not now |

**Amended 4 December 2026.** F8 promotes the integration branch or, with snapshots
enabled, pushes a snapshot ref and promotes that snapshot. Under the adopted
policy, both opening and merging a promotion require a passing Tier 2 record for
its exact tree. Merging also requires the default branch's checks. F2 labels a
flip in local checks. D5 governs Tier 1 quarantine. F3 runs the owner's wider
local check. Revisit if the promotion target, snapshot identity or evidence
required to merge changes.
[ADR 0054](0054-landing-gate-declared-in-the-repository.md)
[ADR 0030](0030-automatic-checks-after-write-batches.md)

## Consequences

- At launch, a shell script's writes are found after it runs, not decided
  before. The README's shell-command row keeps saying so.
- No Git hook, timer or pull request is added to the owner's repository by
  LangSpan, except the pull request `ship --pr` opens when it is run.

## Roadmap

These rows are on the public roadmap. They are worked on in the open after the first
release of `Langspan/LangSpan.dev`, by many agent sessions developing LangSpan with
LangSpan itself; the release does not wait for them. What would change it: F2, F3 and F5 are built (F5's real-host run with Claude Code and Codex calling the landing tools is still to be retained); B5, B21, B25 and F8 follow a user need that the launch behavior does not meet. B26 and B27 are built; B26's run on a host without hooks, and B27's Claude Code run before `commit --mine`, are still to be retained.
