# LangSpan implementation status

## In development on trunk (unreleased)

**Antigravity swarm (#1152), 6 December 2026.** The R8 candidate offers
`agy` as a member or lead at swarm start. It launches with a fixed first
prompt and checks the installed version against 1.5.25. Native swarm
acceptance is pending. Its evidence belongs under `docs/evidence/swarm-antigravity/`.

## Current summary: version 0.60.0, 29 November 2026 <!-- x-release-please-version -->

The crate in `Cargo.toml` is at 0.60.0, the latest release in <!-- x-release-please-version -->
[CHANGELOG.md](../CHANGELOG.md) (29 November 2026; 0.1.0 was the first, on
25 November). `tests/versions_in_docs.rs` fails when this heading names
another version. This summary separates the merged implementation from
retained host evidence. It does not certify a fresh complete test run; a
check result belongs to its exact commit and CI run. Commit IDs, pull request
numbers and CI runs in the launch-bar records below refer to the project's
development history before this repository was published. Every launch-bar
track (L1 to L10 in the [roadmap](roadmap.md)) merged by 25 November, and
PRs #57 and #58 fixed four of the five faults the launch validation found.

**Codex mid-turn delivery.** On Codex CLI 0.172.0, a successful patch
delivered a peer's edit during the turn. In a separate run, the receiver
changed its next patch in response to a directed message. The daemon
recorded one acknowledgment. On CLI 0.173.0, Bash exit 0 and exit 2
produced identical hook output. A message pending across a failed Bash
call arrived in the resumed briefing and was acknowledged once. The mixed-host
Codex and Claude Code run remains pending.
[Evidence and limits](evidence/codex-mid-turn/README.md).

**Codex swarm (#1152).** Interactive Codex CLI 0.174.0 joined from a
Codex-only checkout and identified the swarm and lead from its native
brief. Earlier mixed-host runs recorded a message, a permission prompt,
the jump to its pane and a sandboxed commit refusal.
[Native evidence](evidence/swarm-host-codex/README.md).

**Claude Code swarm (#1146).** On macOS with tmux 3.8, two Claude Code
2.1.337 panes joined before their first turns, quoted their briefs and
exchanged a directed message. The control pane focused a waiting permission
dialog. Keyboard runs inside and outside tmux returned to the shell after
Stop. [Recordings, pane output and coordinator events](evidence/swarm-claude-code/README.md).

**Claude Code swarm lifecycle (#1151, slice 3).** On 6 December the native
lead received one exit notice on its next prompt after a worker's pane closed.
End left the panes open. Stop closed the swarm panes, and the control viewer
exited on its own after its pane closed while the owner's tmux server stayed
alive. Detach and reattach used stand-in agents in real tmux. Core tests cover
the limits of four live members and 16 lifetime members. The native run also
recorded the four-live refusal. [Attempt 5 evidence](evidence/swarm-detach/README.md#native-attempt-5-6-december-2026).

**CI.** `.github/workflows/check.yml` runs a pull request's fast lane on
Linux, the full Linux suite in six shards in the merge queue and on `trunk`,
and both Linux and macOS in six shards on promotion and release pull requests, on `main`
and every night; the nightly run also builds and runs the release binary
([`scripts/check.sh`](../scripts/check.sh)). `.github/workflows/macos-postmerge.yml`
runs the six macOS shards after merge on `main` pushes, once per burst of landings, on a 30-minute schedule and
on manual dispatch (with an optional `sha` input for an ancestor of
`origin/main`). No separate soak job exists; this post-merge macOS full suite
is the soak. `@next` and `@latest` publish on macOS only through
`scripts/green-sha.sh`, which requires a green `macos-postmerge` run on the
published SHA, and a failed run opens or updates the macOS `main-red`
issue.

**Hosts.** Claude Code, Codex and Antigravity have each been verified on a
real host (below). Cursor CLI is verified on cursor-agent 2026.12.01-2cce722
([capture fixtures](../fixtures/cursor-cli-2026.12.01-2cce722/README.md)); the
editor is not yet verified. The [Hermes agent](adr/0053-hermes-agent-adapter.md) ran for real
(Hermes 0.23.5, a local model; events in `fixtures/hermes-0.23.5`, replayed by
`tests/hermes.rs`): a write to a held file and a stale patch were refused
with LangSpan's reason, and the first turn was briefed. Its hooks report the
gateway's directory, not the session's, so the hook reads the session's
directory from the profile's `state.db` and gives no decision without it
(issue #719; tested against a SQLite file of the documented shape, not yet
against a real host's `state.db`). Gemini CLI support was
removed in PR #264 (issue #246,
[ADR 0033](adr/0033-gemini-cli-adapter.md)); Antigravity is the Google host,
and `hook gemini-cli` and `--hosts gemini-cli` are refused with one line
that names the Gemini CLI files to clean by hand.

**Token accounting (J10, issue #92).** With `--usage on`, off by default, the
Claude Code hook reads each turn's new transcript lines at its stop and
records their token counts as `usage_recorded`; `langspan usage` sums them
per session, host and model, with a cost only from the owner's
`prices.json`. A real Claude Code run recorded each turn's counts equal to
the host's own figures, and a resumed turn's stop read only what it added
([evidence](evidence/token-accounting/README.md)). No host run has started a
subagent or ended a turn on an error with it on.

**Git trouble baseline (H10, issue #83).** After each `Bash` call on Claude
Code and Codex, the hook reads the command's result in memory and records a
conflict, rejected push or revert as `git_trouble_observed` (a kind and a
verb only); `langspan git-trouble` adds weekly `git log` counts of commits,
reverts and merges that name a conflict. A real Claude Code merge conflict
was counted once ([evidence](evidence/git-trouble/README.md)); rejected
pushes, reverts and Codex's events are covered by integration tests with
real Git output, not by a real-host run. Not in `report` or the local page.

**Worked examples (C11, issue #48).** A check of the working tree that passes
after a session's last write keeps that session's task as a worked example:
its task line, files, the definitions it wrote and the helpers they call,
from the source index, never code. At a later prompt whose code briefing
names one of them, another session is offered one line about it, once;
never while it is stale, expired or a live peer's files. `langspan example
list|retire` and the MCP tool `langspan_examples` read and retire them. On a
real Claude Code host the offer reached the second of two sessions on the
same task. With it, the session made one call in each of three runs,
against 1, 2 and 2 without it; once, its search went straight to the named
helpers ([evidence](evidence/worked-examples/README.md)). Fewer steps to a
first correct edit are not shown.

**What is merged.** The local coordinator; Claude Code, Codex and
[Antigravity](adr/0035-antigravity-adapter.md) adapters; the
[Cursor](adr/0032-cursor-adapter.md) adapter (CLI verified on cursor-agent
2026.12.01-2cce722; editor not yet verified);
[one-command setup](adr/0040-one-command-setup.md); briefings; source-version checks;
[the end of a reply and of a tool batch](adr/0027-turn-and-batch-events.md),
with Codex `Stop` and `SessionEnd`; [line ownership](adr/0028-line-ownership.md);
the [commit guard and `commit --mine`](adr/0026-commit-guard-and-commit-mine.md);
[break alerts at write time](adr/0029-break-alerts-at-write-time.md) (argument
counts, renames and removals; not same-count changes); [automatic checks after write batches](adr/0030-automatic-checks-after-write-batches.md)
(off by default, not classified; a failure's build errors tell the session
that edited their file to fix it and the others to wait, issue #703, not yet
observed on a host); remote awareness through Git refs (with
`--publish-as-branch`); checks and landing with the landing queue, conflict
hunks and followed file renames ([ADR 0007](adr/0007-check-evidence-integration-and-landing.md));
the source index; notes, messages and handoffs; user-level installation;
partial [shell-write coverage](adr/0011-shell-writes.md);
[region admission](adr/0012-region-admission.md); the read-only
[dashboard](adr/0013-dashboard.md), with its Live view (issue #491: the
homepage hero's renderer drawing `/api/events`, geometry-tested under
`node --test` and served by a real coordinator in `tests/dashboard.rs`; no
browser capture retained yet, [evidence](evidence/dashboard-live/README.md));
the [observation spool](adr/0014-observation-spool.md);
the [protocol conformance suite](protocol/README.md#conformance-suite)
(issue #631: `langspan conformance run` replays the scenario vectors, with
their times, against a coordinator behind an adapter; tested against the
reference coordinator as a process of its own and against a second
coordinator written in Python from the specification, which has registration
and liveness only; no outside implementation has run it);
[version tolerance](adr/0015-version-tolerance.md); the
[release pipeline](adr/0031-releases.md); the
[LangSpan skill](adr/0034-langspan-skill.md) (`install --skill`, off by
default; tested with a temporary home; a real Codex read its `AGENTS.md` section and
quoted its stale-source rule, `docs/evidence/codex-real-host/`);
[protocol subscriptions](protocol/README.md#subscriptions) over the socket and
an opt-in loopback WebSocket ([ADR 0043](adr/0043-coordination-protocol.md#transport),
issues #628 and #653: a subscribed session is pushed a peer's change, tested
with two sessions on a real coordinator over both transports; no hook or host
subscribes yet, and no browser run is retained);
[protocol 1 versioning](adr/0043-coordination-protocol.md#versioning)
(issue #639: wire version 10 plus four named capabilities; a scenario vector
replays a version 3 client beside a protocol 1 client against the reference
core, and the TypeScript client's test names a capability a real coordinator
lacks and is told what it was granted; the coordinator grants all four).
`chained_events` (issue #631) gives each event on a page and in a subscription
frame its `digest`, `prev_digest` and stored JSON; tests against a real
coordinator over its socket and the WebSocket recompute each link, and follow
the chain across a page from one subscription frame to the next, and the
TypeScript client's vector run recomputes every link with Node's own SHA-256.
LangSpan's own clients do not name it, so their pages stay full. The MCP server's tools are listed once, in `TOOL_NAMES` (`src/mcp.rs`,
asserted in `tests/mcp.rs`). The repository has an Apache-2.0 `LICENSE`.

**Roadmap and the launch bar.** A source-level capability review on
25 November 2026 listed 121 coordination capabilities, and a second review
the same day, at `ab28b80`, added 12 more. Every capability that is not yet complete is a
[roadmap issue](https://github.com/Langspan/LangSpan.dev/issues?q=label%3Aroadmap)
holding its specification, each under the ADR that decides it (0011 for the
heredoc rewrite, 0016 to 0025, 0029, 0030); the [roadmap](roadmap.md) indexes
them by area.
A capability counted as built exists in the code; that does not mean a host
has been seen using it.

**Launch validation, 25 November 2026.** The operator tested LangSpan 0.1.0
(`9eaf3a8`, release) on a 12-core Apple M6 with 16 GB of memory and macOS
27.2. The native sessions used Claude Code 2.1.330. The operator retained
the launch report outside this repository. [Study inventory](evidence/benchmark-inventory.md#product-and-delivery-timings).

- With a fresh repository per mode and a warm daemon, every measured event
  met the 25 ms p99 **Target**. The highest p99 was 13.51 ms across 500
  PreToolUse Write processes from two concurrent sessions. In a separate
  4,300-turn run, write latency grew by about 1.3 ms per 100 journal entries.
- Real Claude Code sessions: a conflicting edit refused with the holder and
  symbol named; LangSpan's own stale-source refusal, the first on a real
  host; `git commit -am` held once and `commit --mine` committing only the
  session's hunk; a write-time break alert reaching the model's context;
  landing, run from the terminal and not by an agent, refused on a failing
  combined tree and done once the check passed on exactly that tree; briefings between live sessions in a linked
  worktree.
- The installed binary passed 13 of 14 scripted scenarios, up from 9 of 14
  at `4e7d013`. The heredoc rewrite still lost a peer's edit. On 29 November
  2026, three repeats of that scenario passed with the 0.21.0 debug build
  containing the fix. [Heredoc rerun](evidence/heredoc-rewrite/README.md#the-constructed-event-scenario-re-run).
- In the 25 November release build, the user-level install had PreToolUse
  medians of 18.8 and 19.0 ms in two trials of 200 synthetic calls each.
  The same report summarized the project-level hook as 3–5 ms. Its idle
  PreToolUse Write median was 4.76 ms across 250 calls on the same Mac.
  The study did not isolate the cause of the difference.
- Codex could not be driven (no sign-in under a temporary `CODEX_HOME`, and
  project hooks need the owner's trust approval).

Fixed on `main` since the validation:

- On 25 November 2026, PR #57 compared LangSpan 0.1.0 release builds on
  the same M6 under load. One session cycled through 50 files for 4,300
  writes. At 4,000–4,300 entries, the PreToolUse Write median fell from
  60.3 ms with a full journal scan to 6.8 ms with a per-path scan (300
  calls per build in that band). [Journal growth comparison](adr/0028-line-ownership.md).
  At that revision, cost still grew with the written file's own entries,
  which line ownership needs, and the commit guard still read the whole
  workspace's journal.
- PR #58: Stop, StopFailure, SubagentStop and SessionEnd close a session's
  open shell runs, so a host-refused `commit --mine` call no longer blocks a
  later one; `commit --mine` under another state directory names it; in a
  linked worktree with its own install, the main checkout's hook steps
  aside; a redelivered refusal for unread lines or a stale source is refused
  again. All tested with constructed events, real Git and a real daemon; no
  host run after the fixes.
- Issue #1: a long shell command no longer claims a file another session
  changed through its hooked edit tool while the command ran. Edit tool calls
  leave edit marks, and the shell comparison credits such a file to the
  editor, or to no session when both may have changed it
  ([ADR 0011](adr/0011-shell-writes.md)). At the 4,096-mark cap an edit
  goes unmarked and a shell run it could affect credits nothing. Tested with a real command held
  open while the other session's hooks edit, real Git and a real daemon
  (`tests/shell_concurrent_edits.rs`); the real-host rerun of the reported
  scenario is pending.
- Issue #2: the main checkout's hook steps aside for a linked worktree's
  own install only on Claude Code, the one host seen running both there.
  On Codex (0.171.0 was seen running only the main checkout's hooks in a
  linked worktree) and on Cursor and Antigravity (not observed there), it
  decides under the worktree install's workspace instead; `doctor` reports
  a worktree install the host will not run. Tested with real linked
  worktrees, a real daemon and constructed events; the real Codex run in a
  linked worktree is pending.
- Issue #101: a file a session creates with a whole-file write is that
  session's recorded version and its own lines, including after its own
  formatter rewrites it while another session edits in the same checkout:
  the next edit is compared with that version and admitted, and
  `commit --mine` commits the file. The cause was #98's; these are its
  regression tests. Tested with two sessions' hooked writes, a
  formatter-like shell command (after and during the other session's write),
  real Git and a real daemon (`tests/shell_concurrent_edits.rs`); the
  dogfood run in a shared checkout is pending. Another session's formatter
  rewriting this session's uncommitted lines still leaves them credited to
  neither session (#98), so the next edit is refused once as stale.
- Issue #124: a session's formatter run while another session's shell
  command is still running keeps the lines it only reformatted, of the
  session's own uncommitted lines, that session's; `commit --mine` takes
  them. A line the other command also changed, and another session's lines
  the formatter rewrote, are credited to no session
  ([ADR 0011](adr/0011-shell-writes.md)). Tested with two sessions' real
  hooks, a real command held open by a signal file, a formatter-like `sed`
  rewrite, real Git and a real daemon (`tests/shell_concurrent_edits.rs`);
  the dogfood run in a shared checkout is pending.
- Issue #126: before `cargo fmt` (any form), `rustfmt FILE...` or
  `prettier --write PATH...`, the Bash pre-tool hook on Claude Code and Codex
  names, once, the other live sessions with uncommitted changes in files the
  formatter may rewrite (at most eight files), and never refuses the command;
  the skill advises formatting only one's own files by name
  ([ADR 0011](adr/0011-shell-writes.md)). Tested with two sessions' real
  hooks, a real daemon and real Git (`tests/formatter_notice.rs`); the
  formatters themselves are not run there. A real host reading the notice and
  the dogfood run in a shared checkout are pending.
- Issue #689: that notice is now a hold. The hook denies such a command once
  (coverage `denied_rewrite`) on every host, naming the files and how to scope
  it (`rustfmt FILE...`, `prettier --write FILE...`, or only one's own tests),
  and the same command again runs. A `cargo test` or `cargo nextest run` with
  `LANGSPAN_UPDATE_GOLDEN` set and no test filter is held the same way; one
  scoped with a filter, `-E` or `--test` is not
  ([ADR 0011](adr/0011-shell-writes.md)). Tested with two sessions' real
  hooks, a real daemon and real Git (`tests/formatter_notice.rs`). A line a
  formatter joins from two sessions' lines is now credited to both, so each
  session's `commit --mine` takes its part instead of both refusing it
  ([ADR 0026](adr/0026-commit-guard-and-commit-mine.md); tested in
  `tests/commit_guard.rs`). No real host has run either yet.
- Issue #99: `commit --mine` no longer reports a file as wholly another
  session's because that session made one write whose lines are not known.
  Such a file is still attributed hunk by hunk; a hunk whose lines that
  write may share is refused with the reason ([ADR 0026](adr/0026-commit-guard-and-commit-mine.md)).
  Tested with two sessions' hooked edits in alternation, each inserting above
  the other's, real Git and a real daemon (`tests/commit_guard.rs`); the
  dogfood run in a shared checkout is pending.
- Issue #106: `commit --mine` splits a hunk Git joined from this session's
  lines and another session's at the boundaries between them and commits
  only its own; a hunk where one session's line replaced another's, or with
  a line no session wrote, is still refused with the reason, and a partial
  patch that does not apply exactly to the index commits nothing
  ([ADR 0026](adr/0026-commit-guard-and-commit-mine.md)). Tested with two
  sessions' real hooks adding adjacent list entries in both orders, real Git
  and a real daemon (`tests/commit_guard.rs`), and the exactness check
  against a real temporary repository's index (`src/ownership/commit.rs`); the dogfood
  run in a shared checkout is pending.
- Issue #40 (B27): `langspan status --mine` and MCP `langspan_my_changes`
  list this session's uncommitted files and hunks, each `mine`, `mixed` or
  `unknown`, with the attribution `commit --mine` uses, and change nothing
  ([ADR 0026](adr/0026-commit-guard-and-commit-mine.md), section 3). Tested
  with two sessions' hooked edits, changes no session made, a staged file,
  a `commit --mine` afterwards, real Git and a real daemon
  (`tests/commit_guard.rs`); the Claude Code run calling it before
  `commit --mine` is pending.
- Issue #737: `commit --mine` holds once a commit that removes lines a live
  session added recently, in its journaled writes or in its own
  `commit --mine` commits among `HEAD`'s last reflog moves, naming the file,
  the lines and the session (`reverts` in `--json`); run again, it commits
  ([ADR 0026](adr/0026-commit-guard-and-commit-mine.md), section 4). Tested
  with two sessions' real hooks, real Git and a real daemon, including an
  ended peer and a line no peer added (`tests/commit_revert.rs`). On Claude
  Code, two runs where the agent's rebuild dropped a peer's just-committed
  line: the hold named the peer, and the agent did not rerun the commit
  ([evidence](evidence/revert-hold/README.md)). The shell guard and the
  `pre-commit` hook do not run this check yet.
- Issue #30 (B11): standing decisions. `langspan decide` and MCP
  `langspan_decide` record literal `--keep` and `--avoid` lines for named
  files; `decisions` and `langspan_decisions` list them with author and age,
  and `forget` removes one. The pre-tool write hooks hold once a write that
  adds an avoid line or removes a keep line (coverage `denied_decision`),
  quoting the decision as data; the retry is admitted. Tested with real
  hooks, Git and a daemon for Claude Code edits, heredocs and Codex patches
  (`tests/decisions.rs`) and through MCP (`tests/mcp.rs`). On Claude Code,
  three runs where the agent was asked to add an avoided line: each `Edit`
  was held, and the agent made no further call, quoted the decision and
  asked the person to choose ([evidence](evidence/decision-hold/README.md)).
  That shows receipt and a changed next action, not that the decision
  survived: nobody answered, and a retry would have been admitted.
- Issue #683, first part: `langspan ship BRANCH COMMIT...` cherry-picks the
  named commits in memory onto the remote's pull-request branch (or its
  default branch for a new one) and pushes a fast-forward, never forced and
  never to the default branch; `ship BRANCH --sync` merges the default branch
  into it the same way. On a conflict nothing is pushed and the paths are
  named. Tested with real Git and a bare remote, including another session's
  staged and unstaged edit left as it was (`tests/ship.rs`). Pending: the
  default of the session's own commits since its last ship, an MCP tool, and
  a run from a real host in a shared checkout.
- Issue #725 ([ADR 0054](adr/0054-landing-gate-declared-in-the-repository.md)):
  `langspan land COMMIT...` without `--onto` cherry-picks the named commits
  in memory onto the integration branch `.langspan/land.json` names and lands
  them through the push turn, under the gate that file declares on that
  branch, run on exactly the result; a failing gate prints its first error
  lines and the step that failed, and pushes nothing, and nothing lands
  without the coordinator. This repository's gate is `scripts/land-gate.sh`,
  which runs every check CI runs on a pull request and CI's full lane as CI
  runs it (build once, skip benchmark dry runs, six parallel time shards,
  and the workspace's lint; [ADR 0061](adr/0061-land-gate-matches-ci-full-lane.md));
  `tests/land_gate_ci.rs` reads the workflows and fails when one gains
  a check the gate lacks or the gate stops matching that full lane. Tested with real Git, a
  bare remote, a real coordinator and a real gate script, including two
  landings queued for the turn, and the repository's `close_issue` command
  run once per issue the landed commits fix (`tests/land_gate.rs`; a script
  stands in for `gh issue close`, which no test runs against GitHub).
  `langspan land` with no commits takes the session's own `commit --mine`
  commits that the branch has no copy of, found through the reflog, tested
  with real `commit --mine` commits of two sessions. The push turn lasts
  60 s from each renewal and the landing renews it while its gate runs, so
  a killed landing holds it up for at most 60 s; tested with a gate longer
  than the turn's deadline that keeps the turn and lands, and a landing
  killed during its gate whose turn the next landing takes over. Pending:
  retiring the dogfood script, and a run from a real host.
- Issue #534: the between-step watcher no longer holds a headless Claude
  Code turn. In the #172 benchmark pilot, Claude Code 2.1.332 ran it in the
  foreground under `claude -p` and both agents' turns waited 1,170 s; the
  watcher now exits 0 at once unless `CLAUDE_CODE_ENTRYPOINT` is `cli`
  ([ADR 0002](adr/0002-claude-code-adapter.md)). Tested with the real hook
  binary against a real coordinator (`tests/between_steps.rs`); the live
- Issue #728: `langspan catch-up` brings a shared checkout's branch up to
  date with its integration branch file by file: files nobody edits take the
  new version, edited ones get the incoming change merged into their working
  copy, and any conflict with an edit changes nothing. The sessions whose
  edits were merged into or hold it back are told through the coordinator.
  Tested with real Git and a bare remote, and with a real coordinator and the
  Claude Code hook carrying the message to the edited session's next prompt
  (`tests/catch_up.rs`). Pending: running it after each `langspan land`, and
  checkouts whose filters rewrite files.
  headless run (`tests/live/claude_headless.rs`, run by the owner) and a
  benchmark trial of the LangSpan arm are pending.

**Observed on real hosts (retained on `main`):**

- Claude Code: edits on 2.1.331 ([M2](evidence/m2-claude-code/README.md));
  on 2.1.330 a session-start briefing ([M4](evidence/m4-briefing/README.md)), read
  recording ([M6](evidence/m6-stale-source/README.md)), and the end-of-reply
  and tool-batch events: `Stop`, `StopFailure`, `SubagentStop` and
  `PostToolBatch` ([turn events](evidence/turn-events/README.md), on a debug
  build of the PR #37 branch). Whether the model received a batch briefing was
  not checked.
- Claude Code 2.1.332 told a tripwire note after another session's first write
  of its file, and the agent quoted it ([tripwire note](evidence/tripwire-note/README.md)).
- Claude Code 2.1.330 and Codex 0.171.0 taking sequential turns in one
  checkout on macOS 27.2 arm64 ([mixed hosts](evidence/mixed-hosts/README.md)):
  Codex completed an edit, Claude preserved it, and Codex later declined to
  edit without rereading the changed file. It predates the shell, region,
  dashboard and launch-bar work.
- Codex 0.171.0 on macOS 27.2 arm64, 25 November 2026, with a Claude Code
  2.1.332 peer ([Codex real host](evidence/codex-real-host/README.md),
  issue #110): its hooks fired, a conflicting `apply_patch` and a stale
  source were refused, a linked worktree with its own install was
  coordinated as that workspace, Codex quoted the skill's stale-source rule,
  and `commit --mine` from its shell committed only its hunks. On
  26 November a real Codex sent `Stop`, `SessionEnd` and the first-patch
  snapshot ([Codex turn events](evidence/codex-turn-events/README.md); the
  Codex version was not recorded).
- Antigravity CLI (`agy`) 1.5.14, two runs on 25 November 2026
  ([ADR 0035](adr/0035-antigravity-adapter.md#evidence), issue #110):
  briefings delivered at `SessionStart` and `PreInvocation`; in the repeat
  run of the corrected adapter, admission, conflict and stale-source
  refusals, an allowed harmless command and the install. On 1 December 2026
  ([evidence](evidence/antigravity-whole-file-write/README.md), issue #959 /
  #898, at `0b00e723`), an unread whole-file `write_file` from a stale copy
  over a peer's committed line was refused as `stale_base` at `PreToolUse`,
  and the peer's committed line survived unchanged.
- Two machines, run 3 ([evidence](evidence/two-machine/README.md), PR #45), at
  `592e284`: a Mac and a Claude Code cloud machine published through GitHub
  (the cloud in the branch namespace, the Mac under `refs/langspan/`). Real
  sessions were briefed in both directions: Codex on the Mac quoted a running
  cloud Claude Code session, and cloud Claude Code sessions were briefed about
  the Mac's sessions. No session changed its edit because of a briefing; one
  added a merge-conflict warning. `remote disable` could not delete the ref
  (HTTP 403), so the ref was left holding a withdrawn publication. On Linux an
  exited session leaves the publication at once; on macOS an ended session's
  edits stay published for the 30-minute horizon.

**Not observed on a real host:**

- Cursor's editor agent. The CLI capture for cursor-agent 2026.12.01-2cce722
  is in `fixtures/cursor-cli-2026.12.01-2cce722/`; `beforeSubmitPrompt` under
  `-p`, model quotes of briefings/refusals, and a live dual Claude Code +
  Cursor host turn remain open in that README.
- Line ownership, automatic checks, the landing queue and conflict hunks,
  shell writes, two regions of one file admitted together, user-level
  install loaded by a host, the source-graph tools, messages, and any MCP
  tool called by an agent.
- Across machines: a change of approach caused by another machine's facts,
  simultaneous edits with both sides told, landing, and network failure.

**Releases.** [CHANGELOG.md](../CHANGELOG.md) lists every release from
v0.1.0 (25 November 2026) to v0.10.0 (28 November 2026), cut by the
[release pipeline](adr/0031-releases.md). v0.1.0 listed four macOS/Linux
archives, matching CycloneDX SBOMs, SHA256SUMS and a Sigstore provenance
bundle; the checksums and attestations were last checked on v0.15.1, and its
`install.sh` installed it on macOS and in clean Linux containers for both
targets, writing nothing but the binary
([evidence](evidence/release-install/README.md),
[threat model](security/threat-model.md#release-pipeline)). This describes
published artifacts; it does not extend the native-host acceptance evidence
above. The Homebrew tap `Langspan/homebrew-tap`
([install guide](install.md#use-homebrew), issue #84) holds a v0.16.2
formula that installed, passed `brew test` and `brew audit --strict` on
macOS arm64 ([evidence](evidence/homebrew/README.md)); the release job that
updates it for each release has not yet run. The `langspan` npm package
([install guide](install.md#use-npm), issue #85) is built and not
published: its install step and launcher are tested against a local HTTP
server serving staged archives, and the launcher against this build's
binary, by `packaging/npm/test/`. Staged from v0.15.1's `SHA256SUMS` and
installed from its packed tarball, it fetched and checked the real archive, and
`npx langspan` passed arguments, output and exit status through
([evidence](evidence/release-install/README.md)); no registry install has run. The Claude
Code plugin ([install guide](install.md#use-the-claude-code-plugin), issue
#85) was loaded with `--plugin-dir` in a real Claude Code 2.1.332 session: its
MCP server connected and its hooks admitted and completed a `Write`
([evidence](evidence/claude-code-plugin/README.md)); no install from the
marketplace has run.

**Known open issues.**

- **Hook timeouts on a stalled disk.** A hook's daemon call has a 1.5 s
  budget. Under heavy disk-flush contention, a single SQLite
  `synchronous=FULL` commit can stall past that, and the hook answers
  `timeout`. On 25 November 2026, PR #50 reported timeouts on LangSpan 0.1.0
  in a constrained Linux container (4 of 20 runs of `tests/graph.rs` under
  heavy disk load, 0 of 20 without). The report traced two
  contributors (queueing behind scan recording, and the request's own commit
  stalling), and measured one candidate fix that did not help (5 of 20 after).
  Nobody has measured fsync latency on GitHub's runners. The ways forward
  listed in PR #50 (wait for the next CI failure's detail, a larger
  `--budget-ms` in the graph tests, or revisiting durable commits on the hook
  path under ADR 0001) are the owner's decision, pending.
- **A heredoc that rewrites a file** (`cat > path <<'EOF'`) from an old read
  is now refused once as stale before it runs (issue #24), tested with the
  real hook, daemon and Git, and one line after the closing line is read by
  the same rules. On 29 November 2026, the 0.21.0 debug build passed 3 of 3
  repeats of scenario 5s with constructed events on an Apple M6. A real Claude Code 2.1.332
  session's heredoc rewrite from an old read was refused once and admitted
  after a reread, keeping the peer's line, in 3 of 3 runs of the final
  prompt; in 2 earlier runs the agent added commands after the heredoc,
  one of which (`git status`) still gives no decision
  ([evidence](evidence/heredoc-rewrite/README.md)). Other heredocs and
  scripts still get no decision
  ([ADR 0011](adr/0011-shell-writes.md#a-heredoc-that-rewrites-a-file)).
- **After a script, the lines it replaced**: when a shell command removed
  or replaced lines another live session wrote in the last 30 minutes, its
  tool result names the session, file and lines once, at most 1,200 bytes,
  as coordination data; nothing is undone (issue #24). Tested with the real
  hook, daemon, Git and `/bin/sh`, and seen by a real Claude Code session
  ([ADR 0011](adr/0011-shell-writes.md#after-a-script-the-lines-it-replaced)).
- **A `for` loop over literal words** (`for f in a.txt b.txt; do …; done`)
  is admitted as each pass's literal form before it runs (issue #24),
  tested with the real hook, daemon and `/bin/sh`; a glob or any unknown
  part still gets no decision, and no real host has run one yet
  ([ADR 0011](adr/0011-shell-writes.md#a-for-loop-over-literal-words)).
- **A session that ends with neither `Stop` nor `SessionEnd`** (a killed
  host, for example) keeps an unfinished shell run counting for two hours, a
  shell call's supported lifetime (ten minutes before PR #6, which a
  longer-running command outlived; ADR 0011):
  it can still contest other sessions' changes and make `commit --mine`
  without `--session` see two running sessions (PR #58).
- **No hook for the host's own permission denial.** None is registered or
  verified here, so a Bash call the host refuses stays open until its
  session's reply or the session ends (PR #58), and an admitted edit the host
  refuses holds its admission until the reply ends or the admission's TTL
  runs out (M2, ADR 0027).
- The commit guard still reads the whole workspace's line journal, and a
  write hook's lookup still grows with that file's own entries (PR #57).
- No Cursor hook has run on a real host, and aside from the #959 Antigravity
  stale whole-file write run, none of the launch-bar work after 25 November has
  a Codex or Antigravity run.
- Comparative evidence of reduced rework or manual relay is still open. The
  first live matrix of the [coordination benchmark](../benchmarks/coordination/README.md)
  ([K1 evidence](evidence/k1-benchmark/README.md), 29 November 2026 at
  `efcd8097`, 65 trials, Claude Code on one Mac,
  two families at N = 2 and 5) showed separate clones failing every combined
  build, and awareness only and LangSpan passing every one. LangSpan used
  more tokens and showed no gain over plain awareness on those families, and
  the cross-machine arm delivered no interface notice. A second matrix
  ([private_decision](evidence/k1-private-decision/README.md), 29 November
  2026 at `0c32b413`, 30 trials, N = 2 and 5) used a change whose form
  only its author's session knew. There
  LangSpan passed 10 of 10 combined builds. Clones with peer task text and
  plain clones passed 0 of 20 between them. Including repairs, LangSpan used 1.25 to 1.54
  times the total tokens of the clones given peer task descriptions.
  It is one family built for that case, and it does not measure rework in
  real work. A third matrix ([shared checkout](evidence/k1-shared-checkout/README.md),
  29–30 November 2026 at `34860451`, 120 trials, three families at N = 2
  and 5) added one checkout for every
  session, with and without LangSpan. There the combined build passed in
  every compared trial of both, so LangSpan made no difference to it, and
  LangSpan used about 1.45 times the tokens per accepted task. Its holds
  acted only in `same_file_edits`, 8 times, each write admitted later. The
  duplicate-pickup family has seeded tasks and an oracle, tested in dry runs
  only. These matrices used Claude Code. On 30 November 2026 the driver
  ran two two-session Codex harness checks [without LangSpan](evidence/k1-codex/README.md)
  (modified `45fd0d9f`). It ran two cells twice [with LangSpan](evidence/k1-codex-langspan/README.md)
  (modified `2df53f2b`). These runs checked the harness.
- Windows support is partly built. Of [ADR 0055](adr/0055-windows.md)'s
  slices, (a) to (c) are built in `langspan-windows`: the clock, the
  owner-only file helpers, job objects that end a check's processes
  together, a process probe that knows a process by its ID and creation
  time, and the owner-only named pipe, whose server and client each refuse
  the other end's process unless it belongs to the same user. The ACL
  parsing is tested on every platform; the Win32 tests run only in
  `windows.yml`. All of them passed there on 29 November 2026 (run
  46264923719, `windows-2025`, 23 tests, the pipe's 6 among them). Slice
  (d)'s first half adds `langspan-core`'s and `langspan-graph`'s tests to
  that workflow, and `cargo deny` now checks the Windows target. The
  `langspan` crate's owner-only state files and directories use the
  helpers (issue #757). Its process control uses the job objects and the
  probe (issue #758): every check, notifier and helper it starts runs in a
  process group on Unix or a job on Windows, through `src/process/group.rs`,
  and the on-demand coordinator starts with no console. The coordinator
  serves its named pipe and clients connect to it there (issue #759), and
  file identity reads a volume serial number and file index. The whole
  workspace builds on `windows-2025`, where `tests/windows_coordinator.rs`
  starts a real coordinator, is answered through the pipe, finds a second
  coordinator refused and a stopped one unavailable (run 46325362925, 29
  November 2026: 2 of 2, with the `langspan-windows` crate's 29). Every
  test target builds there too. The line journal, the observation spool
  and wait marks keep their files on Windows (7a7a57da): in run
  46348292745 on 29 November 2026 their tests pass, and 2,720 of the
  workspace's tests pass while 111 still fail. Most of those failures are
  in the Git observer (issue #867), and in hook installation, time zones
  and path forms (issue #868). No run with a second user account is
  retained, and pushing a message into a session (`mcp --accept-push`)
  isn't built for Windows.
- Issue #883: `langspan dispatch run --queue FILE --max N` keeps up to N
  Claude Code agents working through a queue of GitHub issues in a shared
  checkout, off by default behind `"dispatch": true` in `config.json`, on
  the agents' own sign-in, with the prompt from `.langspan/dispatch.md`
  ([ADR 0059](adr/0059-dispatch-agents-from-an-issue-queue.md)). Tested
  with the real binary, real Git, a real coordinator and stand-in `gh` and
  `claude` scripts (`tests/dispatch.rs`), and in process (`src/dispatch.rs`).
  Pending: our own agents started by it for a day, with real-host evidence.

For the current implementation and limits, start with the
[README](../README.md), [usage guide](usage.md), ADRs and their linked evidence.
Check results belong to their exact commit and run; historical pass counts
below are not a total for the current tree.

## Historical checkpoint and implementation records

The records below preserve the state, branch names, environment restrictions
and verification available during each earlier slice. Their statements about
then-missing host evidence or future work are historical. Use the current
summary above and the linked evidence for the latest retained host result.

**Recorded M3 checkpoint:** 24 November 2026. M3 is merged (PR #10, `f0cf4e7`) and
its Linux CI check passed. Automatic briefing is the first slice
after it. Native mixed-host acceptance for M3 is still open. The M2 evidence
further down is historical; it does not certify the shared lifecycle or the
Codex integration.

### Automatic briefing (branch `feat/automatic-briefing`)

M3 (PR #10) is merged at `f0cf4e7`; its full check passed on Linux CI. This
branch adds the first roadmap capability on top of it. Decisions and limits are
in [ADR 0004](adr/0004-automatic-peer-briefing.md).

| Area | Implemented | Remaining boundary |
| --- | --- | --- |
| Session discovery | `SessionStart`, `UserPromptSubmit` and Claude Code `SessionEnd` hooks register, describe and end sessions without any agent action | Codex has no session-end event; subagent events are unsupported. |
| Activity | Per-session record of the 32 most recent successful edits and the owner's task line, derived from events | Times are per daemon generation; a restart hides earlier activity until the session acts again. |
| Relevance | Same checkout or same repository (linked worktrees), current generation, not exited, active within 30 minutes; overlap with the asker's own work first | A worktree joins its repository as it registers (issue #614); if Git doesn't answer within 500 ms there, not before its first complete scan. Separate clones are not grouped. |
| Delivery | `additionalContext` at session start and at a prompt whose briefing changed; 6 peers, 2,400 bytes, labeled as data | Mid-turn changes reach a peer at its next prompt. |
| Interfaces | `langspan brief`, MCP `langspan_brief` (ten tools), protocol 3 with golden vectors | Status is still unpaginated. |
| Portability | Builds and passes the suite on macOS arm64 as well as Linux | Process evidence remains Linux-only. |

**Checks run on macOS 27.2 arm64, Rust 1.100.0:** `cargo fmt --all -- --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`, and
`cargo test --workspace --locked`. The counts are in the pull request. New
tests: seven pure-core briefing cases, four real-daemon cases with real Git
worktrees and the hook executable for both hosts, and a protocol 3 golden
vector. `cargo audit` runs in CI.

**Native host:** Claude Code 2.1.330 delivered a SessionStart briefing to the
model, which quoted it ([evidence](evidence/m4-briefing/README.md)). Codex
0.171.0 ran no hook without the owner's trust approval, so Codex delivery is
unverified on the host. No run yet shows an agent changing its approach.

### Source versions and stale writes (branch `feat/source-versions`)

Decisions, and the exact list of what is prevented, detected or not covered,
are in [ADR 0005](adr/0005-source-versions-and-stale-writes.md).

| Area | Implemented | Remaining boundary |
| --- | --- | --- |
| Read versions | Completed Claude Code `Read` and every reported successful edit record the file's SHA-256 for that session; 128 per session; kept across daemon restarts | Codex reads are not reported by any hook. Files over 4 MiB and symlinks have no version. |
| Refusal | An edit whose file differs from the session's recorded version gets `stale_base` and a host `deny` naming the file and, when known, the peer that edited it | Applies only to edits through a supported hook. Not a filesystem fence. |
| Honest unknowns | A file with no recorded read is admitted with `base_unknown`; the hook diagnostic says it was not compared | First edit of any file by Codex is always in this class. |
| Notice | Files read before a peer edited them are named in the next briefing | Reported edits only; an unreported write is found at the next compared edit. |

New tests: eight pure-core cases and five real-daemon cases in which files
change on disk between hook calls. Native host: Claude Code 2.1.330
recorded reads and refused the stale write with its own check before
LangSpan's hook ran; LangSpan's briefing named the session that had changed
the file ([evidence](evidence/m6-stale-source/README.md)). LangSpan's own
denial has not been produced by a real host.

### Cross-machine awareness (branch `feat/remote-awareness`)

[ADR 0006](adr/0006-remote-awareness-through-git-refs.md). Off until the owner
enables it per workspace.

| Area | Implemented | Remaining boundary |
| --- | --- | --- |
| Transport | One LangSpan-owned ref per participant on the repository's Git remote; `git push` and `git fetch` on a separate thread with a 20 s deadline | Hosted remotes' handling of refs outside heads and tags is untested. |
| Payload | Name, participant ID, sequence; per session host kind, ID prefix, branch, paths editing and recently edited; task line only with `--share-task on`; at most 16 KiB | Source graph, semantic notices and check evidence are not in it yet. |
| Ordering and staleness | Per-sender rising sequence; age from local receipt; dropped after 10 minutes unheard; 2-minute heartbeat while work is listed | No cross-machine clock is used or needed. |
| Failure | Unreachable remote is logged once and retried each pass; local coordination is unaffected; a restart re-receives everything | A push rejected for non-fast-forward is retried on what the remote holds. |
| Control | `remote enable`, `remote disable` (deletes the ref), `remote outbox` (exact payload), `remote_published` events with the exact payload pushed, listed by `remote sent`; no MCP tool | Retention of the published commit chain. |
| Messages ([ADR 0041](adr/0041-cross-machine-messages.md), issue #65) | `remote enable --share-messages on`, restated by each enable; `message ... --remote on` (MCP `remote: true`) checked whole before anything is recorded; at most 8 per publication in 6 KiB, 8 sends per 30 minutes; each leaves the publication after 30 minutes or when retracted, and is never published where the remote refuses forced updates; told once per receiving session, at most 2 per briefing, labeled as from another machine, recorded as `remote_message_delivered` | `--to-participant`, held reasons in `remote outbox` and `messages status` for a remote message are not built; no two-machine or hosted-remote run. |

Tests: six pure-core cases and two integration cases with two daemons, two
clones and one shared remote; for messages, ten pure-core cases and two such
integration cases. **Both daemons ran on one machine.** No
two-machine, hosted-remote or two-developer run exists.

### Check evidence, combined checks and landing (branch `feat/checks-and-landing`)

[ADR 0007](adr/0007-check-evidence-integration-and-landing.md).

| Area | Implemented | Remaining boundary |
| --- | --- | --- |
| Evidence | `check run` binds a command's result to the exact tree it could read; inconclusive if the tree moved or the command did not finish | The command's environment is not part of the identity. Ignored files are not in the tree. |
| Applicability | `check status` compares with the tree now; a pass elsewhere is labeled as not applying; observed changes mark records | Records are local to one daemon. |
| Combining | `integrate check` merges branches onto the fetched target in the object database, reports conflicting paths, runs the check in a temporary checkout | No conflict resolution; order is the owner's; dependencies are not inferred. |
| Landing | `land` pushes only with a passing check for exactly the combined tree; never forced; dry run unless `--apply`; with `--apply` it takes a push turn per workspace and target, fetches inside it, and retries a target that moved up to 3 attempts, landing a new tree only on its own passing check (`--check-again`); MCP `langspan_integrate_check` and `langspan_land` call the same operations | Hosted branch protection untested. Not transactional if recording fails after the push. A landing that finds the turn held waits in a bounded first-come line (8 per target, `--wait-s` default 240 s, cancellable; exit 7 if it does not get the turn). Conflicts are reported with hunks; renames that landed are followed and reported. |

Tests: five pure-core check cases and seven push-turn cases, and nine
end-to-end cases with a real daemon, the CLI, the real `langspan mcp`
subprocess and real repositories with a shared file remote: a concurrent push
between check and landing, two concurrent landings, a target moved by a
teammate's push during the owner's push (refused without a new check, landed
with `--check-again`), a hook refusal that is not retried, and an agent's check
and landing over MCP. No native-agent run uses these commands yet.

Push routing (issue #536, first slice): in a hooked shell call, an agent's
`git push` to the remote's default branch, forced or not, is refused every
time with the exact `land --apply --rebase --check-again` command;
`langspan.defaultBranchPush direct` lets it through. Where a push goes is
Git's answer: the hook runs a dry run of the same lone push, and it refuses a
push combined with another command, one with an option outside a short
allowlist, or one whose dry run fails. Tests: the push
reader's forms (pure), and the shell hook's routing and refusals against real
temporary repositories with a local bare remote. These include mirror remotes,
wildcard refspecs, `push.default`, `remote.pushDefault`, compound commands, and
refused options (`--repo`, `--no-dry-run`, `git -c`) leaving the remote
unchanged. Not yet retained: a native
session whose push lands in one step after main moved, and push retries per
benchmark arm.

### Source index and interface notices (branch `feat/source-graph`)

[ADR 0008](adr/0008-derived-source-index.md).

| Area | Implemented | Remaining boundary |
| --- | --- | --- |
| Extraction | `langspan-graph`: definitions, mentions, imports, export status and signatures for Rust, Python, TypeScript/JavaScript, Go | Name matching only. Other languages are not indexed. |
| Index | Derived `graph.sqlite3`, keyed by workspace, path and content digest; incremental after each scan; rebuilt if deleted | Holds the files the observer's scan versioned (at most 4,096; partial scans keep the rest as last indexed); lags by one scan and one pass. |
| Queries | `graph symbol`, `graph references`, `graph impact`; three read-only MCP tools; bounded, with coverage. `graph symbol --detail` (roadmap D1) adds each definition's body digest, calls, callers by name, notes on its file and last check, from a `calls` table at schema marker 3 | One level of impact. Callers are name matches. Detail is tested with a real daemon, Git repository and MCP client (`tests/graph.rs`, `tests/mcp.rs`); no agent has called it on a host. |
| Notices | Removed exported symbols and changed signatures reach sessions whose files mention the name, at their next prompt | One workspace only. A rename that changes only the name, in one file, is a `renamed` notice (roadmap B10); any other rename shows as a removal. Bodies are compared only to link a rename. |
| Rename callers | `check_calls` with `renamed` (capability `rename_holds`, issue #213) answers which other worktrees' uncommitted files mention each name, with their live sessions; tested in-process against a real index and store. The Claude Code and Codex hooks ask before admission when a file-tool write renames or removes an exported name, and hold that write once per session, file and name, suggesting a forwarding alias; the repeated write is admitted. Tested with two real worktrees, a real daemon and the real hook (`tests/rename_holds.rs`) | Committed, unmerged callers are not found; changed signatures and shell writes are not held. No host run. The `discovered_change` benchmark reports, per arm, the stale-name writes admitted and the time from the change to the last stale caller fixed (`stale_callers`, from the transcripts; unit-tested on recorded stand-in runs); no result from real agents yet. |
| Typed rename | `refactor rename` (roadmap B20, issue #36): a dry-run diff of one definition and every identifier naming it, with comments, strings and other files listed and left; `--apply` writes it as one admitted, journaled edit of a session, and peers on the callers are told the rename. Planning rules tested in-process; the dry run, a peer's hold refusing all of it, the journal and a peer told at its prompt tested with a real daemon, indexer, Git repository and hook (`tests/refactor.rs`). The MCP tool `langspan_refactor` runs the same rename; its dry run and apply tested through a real `langspan mcp` process. `refactor add-parameter` adds a last parameter to the definition and a default argument to every call, placed by each site's role in the syntax tree (`langspan_graph::Role`, tested in-process for seven languages); its dry run, apply, journal and a peer told of the new signature tested the same way, and its dry run through the MCP tool. `refactor move` (MCP operation `move`) moves one Rust or Go definition to an existing sibling file and rewrites each Rust path through the module it leaves, refusing what a path rewrite cannot reach (planning rules tested in-process for Rust and Go); its dry run, a peer holding the destination refusing all of it, the apply, journal and a peer told tested the same way. `refactor recipe` runs `recipes/NAME.json` from the state directory, step by step, each its own admitted change (file rules tested in-process; a two-step rename then add-parameter, and a repository's recipe file not read, tested with a real daemon, indexer and Git) | Name matches, not resolved scopes. `move` covers Rust and Go only. A recipe's steps are separate changes, not one. One Claude Code run: the agent's dry run and apply of a rename through `langspan_refactor`, journaled as its session, and a peer told ([evidence](evidence/typed-refactor/README.md)); add-parameter, move and recipes not run on a host. |

**Split planned work (roadmap B18, issue #34).** `plan WORKSPACE --units
FILE.json` and the MCP tool `langspan_plan_work` take up to 32 units of files
and symbols and return `groups` of units that share no file and have no
one-hop mention between them, the `edges` that join units, the planned files
a live admission or intent holds (`live`), and the index coverage. Without a
complete scan the groups use shared files alone and `by_files_only` says so.
Read-only. Mentions are found by name, not resolved. Tests:
`crates/langspan-core/tests/plan_work.rs` (in process) and `tests/graph.rs`
(real daemon and indexer). One run of two real Claude Code sessions, each
holding one group's files at the same time, had no refused admission
([evidence](evidence/plan-work/README.md)); they admitted files and did not
edit them, and no other host has run it.

**Typed intents (roadmap B17, issue #33).** `intent set --kind
rename|change_signature|remove|move --symbol NAME [--to NAME]` and the MCP
tool's `parts` (up to 8; capability `intent_contracts`) record what a session
plans to do to a symbol. A peer is told in its next briefing when a typed plan
names the same symbol as its own, or when the index finds the symbol mentioned
in a file the other session worked on, and the renamer is told of that peer;
with no finished scan the briefing says prediction is unavailable. Informs
only. A name match, not a resolved call; the command line takes one part. Tests:
`tests/typed_intents.rs` (real daemon, index and Claude Code hook) and
`crates/langspan-core/tests/typed_intents.rs` (in process). One run of two
real Claude Code sessions, one declaring the rename, had the other quote the
plan and answer with the new name
([evidence](evidence/typed-intents/README.md)); no other host has run it.

Tests: four extraction cases across the languages, including hostile and
oversized input, and two end-to-end cases with a real daemon in which files
change on disk. No native-agent run uses the index yet, and no measurement
shows it improving an outcome.

### Recap, remembered notes and diagnostics (branch `feat/recap-remember-doctor`)

| Area | Implemented | Remaining boundary |
| --- | --- | --- |
| Recap | `recap WORKSPACE` and MCP `langspan_recap`: a bounded account from projected state, under 48 KiB | One workspace at a time. `status` is bounded the same way and pages full history with `status --all`. |
| Notes | `remember` / `forget` and MCP tools; one line of at most 400 bytes about the workspace or up to 8 files; told to sessions working there; kept across restarts; 64 per workspace | Local only. Any local session can read and forget any note. |
| Scan outcome | A failed scan is state (`scan_failed`), recorded once per distinct reason and cleared by a complete scan | The reason is the observer's own bounded message. |
| Reserved numbers | `reserve SESSION KEY [AFTER]` (capability `reservations`, [ADR 0044](adr/0044-reserved-numbers.md), issue #299) takes the next number of a counter per repository; other running sessions' claims appear in briefings. Two sessions in two worktrees getting different numbers and seeing each other's claim is tested in-process (`crates/langspan-core/tests/reservations.rs`); the CLI reply and briefing line in `tests/golden/transcript/coordination.txt` | No MCP tool. Numbers are not read from files or branches. No host run. |
| Doctor | `doctor [--root DIR]` checks the coordinator, workspaces, scans, index coverage, publication and installed hooks; exit 1 if anything needs attention; `--json` | It cannot see whether Codex has approved its hooks. |

Sixteen MCP tools. Tests: four pure-core cases and two end-to-end cases,
including a directory that is not a Git repository becoming one.

### M3 implementation (merged)

[ADR 0003](adr/0003-native-coordination-observation.md) records the new local
decisions. [ADR 0001](adr/0001-local-coordination.md) still defines cooperative
admission: the daemon does not fence later filesystem writes. All local
participants must use the same daemon/state directory.

| Area | Implemented in this working tree | Remaining boundary |
| --- | --- | --- |
| Native hooks | Shared typed lifecycle for Claude Code and Codex; bounded semantic input digest; exact retry identity; canonical scope and input mismatch observations | The digest identifies tool input, not the source version read by the model. |
| Codex | Bounded canonical `apply_patch` pre/post parsing for additions, updates, deletions and moves; unsupported/unknown cases explicit | Source-derived fixtures against an unverified alpha-host contract; native acceptance pending. |
| Workspaces | Distinct physical worktree identities, daemon-verified nested linked roots, active-parent-claim check and permanent descendant-path exclusion | Related work in different worktrees is not automatically delivered to agents. |
| Process evidence | Linux (`/proc`) and macOS (`/bin/ps`) process-incarnation identity, optional recognized-host ancestry (Claude Code, Codex, Antigravity, Grok through Claude Code hooks), explicit CLI attachment, alive/exited/unknown status | Point-in-time evidence only; no lease extension or authority. The exit of a process already bound to the session ends the session and completes its active leases; an exit seen before any binding ends nothing, and a stale exit after a verified resume is refused. No other-platform process backend. |
| Git observer | One bounded background worker, file content/kind observations, initial dirty baseline, local branch/HEAD commit and tree observations | Unattributed and periodic; incomplete scans retain the last complete view. No full logical change records. |
| Storage and reads | SQLite schema 2; protocol 2; durable individual facts and complete snapshot projection in one transaction; byte-bounded event/changes pages | Retention policy and durable coverage summary remain open. `status` is a bounded current view; `status --all` pages every record within the frame (issue 97, tested with 10,000 closed admissions), a record larger than a page in ordered parts (tested with an automatic check and a session's known versions at their limits). `land` retries, `doctor` and `auto-check` read what the view left out complete. |
| CLI/MCP | `changes WORKSPACE`, `session attach-pid`, and nine MCP tools including read-only `langspan_changes`; status includes liveness | Reading facts is not proof of automatic context delivery before an edit. |
| Installation | Claude/Codex project hooks with explicit apply, stable ownership markers across executable moves, settings preservation and symlink refusal | Host trust, native permissions and new native-host acceptance remain separate. |

#### Scheduling, freshness and input limits

The daemon offers one round-robin Git scan every two seconds with a two-second
scan budget. N registered workspaces therefore have a nominal revisit time of
about N × two seconds before load or overruns. This is a configured schedule,
not a measured global freshness bound. Scans version at most 4,096 files, read
at most 4 MiB per file and 64 MiB in all, and permit 4 MiB of Git output and
1,024 local branches. Over the content bounds a scan is partial and records its
coverage (ADR 0003); over the output or branch bounds it fails.
The snapshot projection is also bounded to 4 MiB when serialized.

Liveness maintenance visits at most 64 process bindings per one-second pass and
rotates through larger sets. Unchanged non-exited samples are coalesced for
15 seconds. Restart makes prior process status unknown until a fresh probe;
old scan summaries retain their original generation. Observation milliseconds
are monotonic within a daemon generation, not timestamps comparable across
restarts or machines.

Hooks retain the default 1.5-second absolute budget, 5-second installed host
timeout and 30-second admission TTL (maximum 60 seconds). The envelope limit is
8 MiB, Codex patch limit 4 MiB and admitted scope at most 64 paths. These are
bounds, not measured M3 p99 latency claims. An ordinary permission prompt can
outlive a lease; a later callback reports a late observation without proving
the write's exact time.

#### Current verification and native-host acceptance

Focused core, parser, real-Git, SQLite, process, installer and protocol checks
exercise the new boundaries; final commands and totals belong to the current
PR/check result. Critical regressions include observation scope/input mismatch,
same-session concurrent holders, process-incarnation replacement, restart
liveness, passive disk facts, same-digest file-kind changes, verified worktree
overlaps and an active parent claim during child registration. Guard-removal
mutation checks were run in isolated copies for these core invariants.

The current executor still cannot bind the daemon's Unix socket:

```text
bind local Unix socket: Operation not permitted (os error 1)
```

The real-daemon suites remain enabled for CI. Compiling them is not a passing
runtime result. The merged PR #9 CI result is a baseline result, not the new M3
check. Do not infer full-workspace green or native acceptance from targeted tests.

[M3 Codex evidence](evidence/m3-codex/README.md) records the installed
`codex-cli 0.172.0-alpha.2`, source-derived payload fixtures and two native launch
attempts. Both stopped before a model request with
`failed to initialize in-process app-server client: Read-only file system
(os error 30)`. The exact installed alpha source tag was not retrieved. No
Claude Code executable is installed in this executor. No current mixed-host or
linked-worktree native acceptance is claimed.

Still required for M3: retained actual host payloads and tool outcomes; Claude
Code plus Codex conflict and unrelated-work runs in one checkout; the linked
worktree pair; permission coexistence; supported post observation; unsupported,
cancellation/missing-post and bypass-edit cases. Protocol 2 and the shared
lifecycle changes make this a new acceptance task even though M2 has valid
historical Claude evidence.

#### Product gaps retained explicitly

The M3 capability review identified three distinctions:

- **Source-base validation:** M3 binds a tool call to its semantic input, but does
  not prove the file version the agent read. An old whole-file replacement may
  be admitted after the previous holder finishes. Keep this case in the benchmark.
- **Change records:** branch-head observations contain local ref/commit/tree
  facts. Stable change identities across rebases, affected paths, integration
  bases and check applicability belong to the later versioned-change slice.
- **Agent awareness:** edit hooks perform admission and record observations;
  they do not provide a briefing before the model selects an edit. M4 requires
  a verified context-delivery path and an observed change in approach, without
  owners relaying messages. A graph is not required for that first proof.

The M5 benchmark harness is being prepared alongside M3. Product-outcome results
remain pending. Coverage reporting is still needed before
the proposed product release; a last successful scan does not prove a later
failed scan covered the workspace. Failed hooks and unavailable daemons still
have only best-effort host-side diagnostics.

### Historical M1 foundation

Date: 24 November 2026. Original source baseline:
`c5ec9037c931e0cb0780e99dee4e759f6354db93`. The following records the initial
implementation and its observed local checks, not a current M3 test count.

#### Delivered in M1

- Pure Rust domain crate with event decisions, validated replay, normalized file
  keys, whole-set admission, intent lifecycle, expiry and restart invalidation.
- A single SQLite owner with WAL/FULL durability, schema versioning, an ordered
  event log and original-command/outcome receipts committed atomically.
- A foreground Unix-socket daemon with an exclusive lifetime lock, owner-only
  files, bounded clients/queue/frames and explicit unavailable outcomes.
- Physical workspace and path canonicalization, escaped symlink/traversal
  rejection, alias unification and overlap checks within one coordinator.
- A CLI with readable/JSON results, explicit mutation IDs and meaningful success,
  conflict, error and inactive-replay exit codes.
- Eight typed MCP tools using the official SDK and the same daemon operations.
- Pinned toolchain/dependencies, build/check commands, CI, ADR, dependency notes
  and a STRIDE review. No existing Claude security settings were weakened.

[ADR 0001](adr/0001-local-coordination.md) defines the guarantee. All participants
must use the same daemon/state directory. Logical session registration does not
establish vendor-agent integration or process liveness. A historical admitted
outcome is distinct from current lease validity. No filesystem fencing is claimed.

#### M1 verification evidence

Tests were written against deliberate unimplemented boundaries first. Observed
red results included missing registration events, `SQLite store is not implemented`,
`local coordination daemon is not implemented yet`, and an MCP initialize
connection closure from the adapter stub. They were not counted as passing tests.

The isolated Linux development environment runs Rust 1.100.0 with bundled SQLite.
The named compiler pin was repaired after concurrent rustup setup; temporary
`+stable` runs used the same verified Rust/Cargo 1.100.0 release.

| Verification | Observed locally |
| --- | --- |
| Pure core state-machine and behavioral suite | 20 passed |
| Core dependency/import boundary | 1 passed |
| Real SQLite store/recovery/rollback suite | 8 passed |
| CLI parsing/help and protocol vectors | 6 passed |
| Client deadline checks using real socket pairs | 3 passed |
| Real MCP subprocess discovery, typed errors and frame boundary | 3 passed |
| Live daemon, CLI-to-daemon and MCP-to-daemon socket suites | Blocked by this executor's Unix-socket bind restriction; tests remain enabled for CI |

The actual socket failure was:

```text
bind local Unix socket: Operation not permitted (os error 1)
```

An elevated test attempt was rejected because this executor disables sandbox
approvals. No socket test was changed to skip or pretend to pass. The
[GitHub workflow](../.github/workflows/check.yml) runs the complete unfiltered check
on a normal Linux runner; its check result is required before merging this slice.
The PR/check run is the authoritative record of that full-run result.

Critical-path mutation checks were performed in isolated copies or briefly
restored source:

- Disabling conflict rejection made the whole-set test fail: `Admitted` was
  returned where `Conflict` was expected.
- Publishing state before SQL commit made the real-trigger rollback test fail:
  `uncommitted state must never be published`.
- Raising the MCP frame cap made an oversized initialize request succeed and
  failed the frame-boundary test. The 64 KiB cap was restored and passed.

Local component verification commands:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p langspan-core --locked
cargo test --lib --locked
cargo test --test store --test cli --test protocol --locked
cargo test --test mcp --locked -- --skip stdio_operations_share_daemon_state_and_preserve_retry_and_conflict_results
cargo build --workspace --release --locked
cargo audit
```

The targeted MCP command explicitly excludes the known socket-dependent test in
this restricted executor. The full check and CI use `cargo test --workspace
--locked` without exclusions. No application performance, signed-release,
macOS/Windows or live vendor-agent benchmark is claimed by this implementation.

### Historical M2: Claude Code adapter

Date: 24 November 2026. Built on the proposed build contract, with the decisions in [ADR 0002](adr/0002-claude-code-adapter.md). These retained results concern the M2 implementation and its test environment.

#### Delivered

- `Observe` command and `OperationObserved` event in the pure core. An observation records the host-reported result and its relation to the named admission: current, completed, expired, invalidated or not admitted. It also lists other sessions' current holders. It never grants, renews, completes or reactivates a lease, and a test proves that.
- `langspan hook claude-code`:
  - PreToolUse admission for `Edit` and `Write`, with a JSON `deny` only for a current conflict and no decision otherwise.
  - PostToolUse and PostToolUseFailure observation, with completion only while the admission is still valid.
  - Never `allow`, never exit 2.
  - Versioned digest retry identities.
  - Bounded input and a 1.5 s total deadline.
- `langspan hooks install|remove claude-code`: a dry run by default; `--apply` writes `ROOT/.claude/settings.local.json` and preserves other settings.
- Sanitized Claude Code 2.1.331 hook event fixtures and an observe request golden vector.

#### Verification

The M2 evidence records `sh scripts/check.sh` passing in its Linux environment, Unix-socket suites included, with `cargo-audit` 0.23.0 installed for that run:

| Test target | Passed |
| --- | --- |
| Library unit tests (SHA-256 vectors, wire IDs, host fixtures, deny shape, file keys, installer, client deadlines) | 13 |
| `tests/cli.rs` (includes install dry-run, apply and remove) | 3 |
| `tests/daemon.rs` | 6 |
| `tests/hook.rs`: real daemon with the hook as a child process (conflict, duplicate delivery, changed input, expiry, restart, failure and interrupt, directly committed admission followed by a post, unavailable and unsupported) | 7 |
| `tests/mcp.rs` | 4 |
| `tests/protocol.rs` | 5 |
| `tests/store.rs` | 8 |
| `langspan-core` architecture, coordination and observation | 1, 20, 10 |
| **Total** | **77** |

`cargo audit` reported the existing `RUSTSEC-2026-0543` (`chrono` unmaintained) warning and no vulnerability.

**Mutation checks**, each restored afterwards:

- Letting an observation set its lease back to active failed two core tests.
- Replacing the JSON `deny` with `allow` failed the hook conflict test.
- Treating a conflict as no decision failed it too.
- Dropping the observation's admission link failed six hook tests.

**Real-host acceptance** with Claude Code 2.1.331, recorded in [the M2 evidence](evidence/m2-claude-code/README.md):

- a supported edit;
- a conflicting edit denied while another session waited at its permission prompt;
- unrelated work proceeding;
- the host's own prompt and permission refusal left intact;
- a prompt held past expiry, recorded as a late observation;
- Esc at the prompt, with no post event and the admission expiring;
- a daemon restart between pre and post, recorded as invalidated;
- daemon unavailable, with no decision.

On 24 November 2026, the LangSpan 0.1.0 release build of the M2 adapter
(`9c6f6be` and `a38dff1`) ran against a warm daemon in a four-CPU Linux
Xeon container. After five warmups, 200 PreToolUse processes took 2.61 ms
at p50 and 3.70 ms at p95 from spawn to exit. [Per-process timings](evidence/m2-claude-code/hook-path.csv).

#### Limits recorded at M2

These are detailed in the evidence:

- best-effort failure records only;
- a host-side permission denial holds its admission until the TTL ends;
- denials are receipts rather than events;
- event pages over 64 KiB fail;
- duplicate host delivery was not produced by the real host.

M3 implements the Codex parser and Linux process observations described above.
Byte-bounded event pages also address the M2 oversized-page failure. macOS,
cross-platform acceptance, coverage accounting and retention remain open.

<a id="next-implementation-work"></a>

### Historical next implementation work

1. Complete the current integration checks and new native-host M3 acceptance,
   retaining exact versions, failures and the linked-worktree case.
2. Run M5's product benchmark with failures kept, including stale replacement,
   permission waits, worktrees, unrelated work and observation coverage.
3. Implement bounded context delivery plus coverage and paginated current views
   for the proposed M4 product proof. Obtain the owner's concrete remote
   publication and participant choices before that data flow.
4. Add M6 versioned change/check evidence, with exact input identities and stale
   applicability; keep genuine source-base validation explicitly separate from
   semantic tool-input hashing.
5. Keep M7 code context conditional on M5's evidence. Validate the selected
   platforms and distribution/signing path, and settle the release/license
   choices before release.

### Dependency audit caveat

The initial audit returned one unsuppressed maintenance warning for transitive
`chrono` 0.4.45 (`RUSTSEC-2026-0543`, introduced by the official MCP SDK/schema
stack), with no fixed upgrade available. No vulnerability finding was reported.
See [dependency notes](dependencies.md); do not describe this as a zero-warning
audit. It is separate from the socket-execution restriction.
