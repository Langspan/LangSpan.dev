# Plan: ADR 0063 slice 5, how far a run goes, its checks, modes, limits and report

Refs #1142 and #1153. Implements slice 5 of [ADR 0063](../adr/0063-start-a-crew-from-langspan.md). This plan describes planned behavior; swarms are not yet built or released. It builds on the plans for [slice 2](0063-slice-2-swarm-start.md), [slice 3](0063-slice-3-panes-and-end.md) and [slice 4](0063-slice-4-more-harnesses.md), and on the code on `trunk` by 4 December 2026.

## 0. What is in and out of scope

**In slice 5:**
- How far a run goes, chosen per run and remembered: checks, landed, production, backlog (ADR item 13).
- A swarm can't approve its own checks: a run that changed protected tests or check configuration stops at an open pull request (item 14).
- The two autonomy modes, "Your settings" and "Fully autonomous" (item 15).
- The run's limits: most sessions at once, time, spend, a red integration branch, the backlog's scope. A limit reached pauses the run and says why (item 16).
- Pause and resume from the control pane (item 10, deferred from slice 2).
- The final report, which feeds the Value view's cost per accepted change (item 17).

**Deferred:**
- A hard spend bound. The ADR's consequences require enforcement shown across concurrent sessions, missing usage reports and in-flight work first. Slice 5 offers a measured spend limit labeled as partial where it is (section 2.5).
- Slice 6: Ember.

**Boundary decision.** The protected-check rule binds LangSpan's own paths to the integration and default branches (`langspan land`, `langspan promote` and the run's own merge). A member can still run `git push` itself: admission is cooperative ([AGENTS.md](../../AGENTS.md)). The repository's branch protection stays the boundary that holds against that, and the run report names any push LangSpan did not make (section 2.2).

## 1. Each requirement mapped to modules

| Requirement | Pure core (`langspan-core`) | Adapter or application | Interface |
| --- | --- | --- | --- |
| How far, per run | `SwarmStarted` gains `scope: RunScope` (`Checks`, `Land`, `Production`, `Backlog{label or milestone, then: Land or Production}`) and `mode: RunMode`; `SwarmBrief.scope` replaces the fixed "until its checks pass" line | `src/swarm.rs` stores the remembered choice in `<state>/swarm/choice.json` | start screen choices replace slice 2's read-only lines |
| Ending at each stage | `SwarmEnd` reasons `checks_passed`, `landed`, `released`, `queue_empty`, `needs_review`, plus slice 3's | new `src/swarm/run.rs`: the stage driver in the control pane's process | the run view's stage line |
| Checks without landing | – | `src/landing/gate.rs`: a `check_only` path of the existing gate run (fetch, pick onto the tip, run the gate on exactly the result, no push) | `langspan land --check-only` |
| Protected-check rule | – | `.langspan/land.json` gains `protected`, read from the integration branch like `gate`; `src/landing/gate.rs` refuses a swarm landing that touches it; `src/swarm/run.rs` pushes the run's commits to a review branch through `langspan ship` and opens a pull request through the owner's `gh` | the run view shows "Stopped for review" with the pull request link |
| Autonomy modes | `RunMode{YourSettings, FullyAutonomous}` in `SwarmStarted` | `src/swarm/hosts.rs` adds each host's bypass flag only for `FullyAutonomous` | start screen, with the warning text |
| Limits | `SwarmLimits{max_sessions, time_s, spend: Option<SpendLimit>, stop_on_red: bool}` in `SwarmStarted`; `Command::SwarmPause{reason}`, `SwarmResume`; `Swarm.paused` | the stage driver checks time, spend and the integration branch | pause and resume keys |
| Pause takes effect | `admission` refuses a swarm member's write and command admission while its swarm is paused, with the reason | hooks unchanged: they already deliver the core's refusal | – |
| Spend | – | `src/usage` (Claude Code transcripts read at `Stop`, `src/usage/turn.rs`) and `prices.json` (`src/usage/report.rs`); other hosts reported as unmeasured | the run view's spend line, marked "partial" when any member is unmeasured |
| Red integration branch | – | `src/swarm/run.rs` reads the integration branch tip's check runs through `gh`, as `src/landing/promote.rs` reads `statusCheckRollup` | – |
| Backlog | – | `src/swarm/run.rs` lists open issues in the scope through `gh`, ordered by `.langspan/wsjf.json` (`src/value/ranking.rs`) | `langspan swarm next --session LEAD` |
| Report | `Event::SwarmReported{swarm_id, report_digest}` | `src/swarm/report.rs` writes `<state>/swarm/<id>/report.json` (`0600`) | `langspan swarm report [SWARM]`, the control pane's last screen, the Value view |

**Single owners kept:**
- The gate stays the repository's, read from the integration branch (`src/landing/gate.rs`: "The gate is read from the integration branch as fetched, never from the commits being landed"). The protected list is read the same way, from the same file.
- GitHub is reached only through the owner's own `gh`, as `promote` does, so LangSpan holds no credential.
- Admission keeps `decide` and `apply` as its only entry points; the pause check is one more rule in the pure core.
- The control pane's process remains the only process that acts for the run (opens panes, drives stages). The coordinator still spawns nothing.

## 2. Key decisions

### 2.1 How far a run goes

The stage driver runs in the control pane's process, once every 10 s and after each ledger change. It never acts for an agent; it checks and records.

| Scope | The run ends when | What LangSpan does at the end |
| --- | --- | --- |
| Checks | every ledger task is `done`, and the gate passes on the run's commits picked onto the integration branch's tip | nothing is pushed; the report names the passing tree |
| Land | every ledger task is `done`, and every commit a member made with `commit --mine` since the start is on the integration branch (`git cherry`, as `gate::unlanded` does) | nothing more; a promotion pull request the workflow opens stays open for review |
| Production | as Land, then the owner's process runs `langspan promote --merge`, which merges only at the head commit whose checks passed (`gh pr merge --match-head-commit`), then watches the default branch's workflow runs for that commit read-only until they finish or 2 hours pass | the report names the merge commit and each deploy run's result; LangSpan never runs a deploy |
| Backlog | the scoped queue is empty or a limit is reached; each issue is taken as Land or Production, chosen with the backlog | as above for each issue |

- **Who lands.** Members land their own commits with `langspan land`, as today. The stage driver doesn't land for them; it observes.
- **Production consent.** Starting a run with scope Production is the owner's consent to merge for that run only. `SwarmStarted` records it with the time, and the report shows it. Required human approvals and branch protection still apply: `promote --merge` waits on them, and the run view says "Waiting for required review on #N". The time limit keeps running while it waits.
- **Backlog text is untrusted.** `langspan swarm next` prints the next issue's number, title and link for the lead, labeled as text from the tracker. Nothing from an issue enters the brief (item 6). The lead adds ledger tasks from it as it would from the owner's task.
- **Backlog order.** Issues in the label or milestone, open, without an assignee, ordered by WSJF from `.langspan/wsjf.json` where scored and by issue number otherwise. One issue at a time; the next comes when the lead asks for it.

### 2.2 A swarm can't approve its own checks

**What is protected in this repository.** [Engineering practice](../engineering.md) defines protected verification: "reference implementations, behavioral contracts, golden inputs and expected results, critical invariants, historical regression cases, and the machinery that selects or runs them", with an inventory starting at "the core decision harness and vectors, protocol vectors, integration goldens and their comparison helpers, the invariant catalog and its critical checks, and retained regression inputs", plus "the workflow, baseline runner and policy that select them". It also warns: "A path rule alone cannot detect lost coverage when a caller stops invoking a protected check."

**Two checks, because a path list alone is not enough.**

1. **A declared list.** `.langspan/land.json` gains `protected`: a list of path patterns (`git` pathspec, glob magic), at most 128, read from the integration branch like `gate`. A landing of commits made by a swarm member whose diff against the base touches a protected path is refused before the gate runs, with code `protected_change` and the paths. This repository's first list, from the inventory:
   - `crates/langspan-core/tests/decision_golden.rs`, `crates/langspan-core/tests/golden/**`, `crates/langspan-core/tests/fixtures/**`
   - `scripts/frozen-decision-oracle.sh`, `.github/workflows/decision-oracle.yml`
   - `tests/quick/command_vectors.rs`, `tests/event_vectors.rs`, `tests/quick/outcome_vectors.rs`, `tests/golden/**`, `tests/support/golden.rs`
   - `fixtures/**` (retained host captures and regression inputs)
   - `.langspan/land.json`, `scripts/land-gate.sh`, `scripts/gate-tests.sh`, `scripts/check.sh`, `tests/land/land_gate_ci.rs`
   - `.github/workflows/**`
   - `scripts/ratchets.py`, `scripts/ratchets/**`, `scripts/coverage-baseline.tsv`, `scripts/content-check.py`, `scripts/content-blocklist.txt`
   - The gate's own files are protected even when the list omits them: each element of `gate` and `repair` that names a file in the tree.
2. **The gate's own files are the base's.** Today `land` reads the gate's argv from the integration branch but runs it in the candidate checkout (`src/integrate.rs` spawns it with `current_dir` set to the candidate), so `sh scripts/land-gate.sh` runs the candidate's copy of the script. A swarm commit could remove a step, such as `frozen_decisions`, which already fetches `scripts/frozen-decision-oracle.sh` and the harness and vectors from the base. Rule 1 covers this by protecting each file the gate names. Before the gate runs a batch that holds a swarm landing, `land` also compares each protected path in the gate checkout with the base, and refuses on any difference that came from a swarm commit. That comparison is the ADR's "the merge gate runs the checks from the base revision" made checkable. It doesn't restore files: a batch can hold a hand-started session's intended change to a protected file, which normal review covers.

A protected file the list misses is not covered. The list's review belongs to the owner (owner question c).

**What a swarm landing is.** A landing whose commits were made by a member session: `commit --mine` writes the session ID into the reflog message, and `land` already reads it (ADR 0054, "The session's own commits by default"). A commit whose author session is a member of a running or ended swarm counts.

**What happens on a protected change, whatever scope was chosen.**
1. `land` refuses with `protected_change`, naming the paths, and tells the member to tell the lead.
2. The stage driver sees the refusal event, pauses the run with reason `needs_review`, and pushes the run's unlanded member commits to `langspan/swarm-<id>` with `langspan ship`, which never pushes to the default branch and never forces.
3. It opens a pull request from that branch to the integration branch through the owner's `gh`, with a body LangSpan writes: the run, the protected paths changed and the ledger's tasks. Agent text goes in a quoted, labeled section.
4. The run ends with reason `needs_review`. The owner reviews the pull request as any other.

**The frozen decision check and new commands.** The frozen run "names the wire commands added since the base and leaves them unjudged" ([engineering practice](../engineering.md)); review must check that a new command has a case. A swarm run that adds a wire command is a contract change, which needs the owner's decision ([AGENTS.md](../../AGENTS.md), "Record the owner's decision on contract changes"). The gate's frozen step prints those names; `land` reads them from the gate log's fixed line and treats a non-empty list like a protected change (owner question d).

**Pushes LangSpan didn't make.** The stage driver compares the integration branch's new commits with the landings it saw. A member commit that arrived by another route is named in the report: "landed outside LangSpan: SHA". Nothing more can be claimed without branch protection.

### 2.3 Autonomy modes

- **Your settings** (default): slice 2 to 4 behavior. No bypass flag. A prompt waits in its pane; the control pane flags it.
- **Fully autonomous**: each host's bypass flag is added to its argv, and nothing else changes:
  - Claude Code: `--permission-mode bypassPermissions`
  - Codex: `--dangerously-bypass-approvals-and-sandbox`
  - `cursor-agent`: `--force`
  - `agy`: `--dangerously-skip-permissions`
- No mode passes Codex's `--dangerously-bypass-hook-trust`, a `--trust` flag, `--worktree` or `--bare`: hooks must still run and admit, and every agent stays in the shared checkout.
- The start screen says, beside the choice: "Agents run without asking you. LangSpan still holds overlapping edits and gates landing. ADR 0059 refuses this for `dispatch`; swarms allow it only when you choose it here."
- The mode is chosen in onboarding and changeable per run; the run's mode is recorded in `SwarmStarted` and shown in the report.
- Fully autonomous does not relax the protected-check rule, the limits, ADR 0062's commit permission or branch protection.

### 2.4 Pause

A limit reached, or the owner's pause key, records `SwarmPaused{reason}`. While a swarm is paused:
- The core refuses a member's admission for a write or a command, with the fixed reason "The run is paused: REASON. Wait for the owner." Reads and messages continue, so a member can finish reading and report.
- The control pane names the reason and offers Resume (raise the limit first, for a limit) and Stop.
- Paused time counts against the time limit, as the ADR counts time waiting at a prompt. A run paused for its time limit resumes only with a higher limit.

Pausing does not freeze a model mid-turn: a turn in flight runs on and its next admitted action is refused. Sending `SIGSTOP` to agents was rejected: it breaks their network calls and terminal state, and the owner could not type into a frozen pane.

**Invariant.** Pause only adds refusals; it never grants, extends or releases a lease. A lease held at pause time expires on its own schedule (the liveness rule in [AGENTS.md](../../AGENTS.md)). Property-test it: across random interleavings of admissions, pause and resume, no admission is granted to a member of a paused swarm, and the lease table after resume equals the one a run without the pause would have, minus the refused admissions.

### 2.5 Limits

| Limit | Default | Measured by | When reached |
| --- | --- | --- | --- |
| Most sessions at once | the onboarding cap, 4 | the core's live member count (slice 3) | `SwarmAdd` refused; not a pause |
| Time | 2 hours | wall clock from `SwarmStarted`, through the coordinator's clock anchor | pause |
| Spend | none; set per run | Claude Code token counts from `src/usage` at each `Stop`, priced from `prices.json` when present, else counted in tokens | pause |
| Red integration branch | on | the integration branch tip's check runs through `gh`, every 60 s, bounded to 10 s per call; red means a completed failing required check | pause, with the failing check's name |
| Backlog scope | the label or milestone | the issue list | the run ends with `queue_empty` |

**Spend is partial, and says so.** Only Claude Code's usage is read today. Codex, `cursor-agent` and `agy` members are listed as "not measured", and the spend line reads "at least $X (2 of 3 agents measured)". Usage arrives at `Stop`, so in-flight turns are not counted until they end; the limit can be overshot by up to one turn per member. That is why slice 5 offers a measured limit, not a hard bound. A hard bound needs the demonstration the ADR names (owner question e).

**`gh` unavailable.** The red-branch and backlog checks need `gh` signed in. Without it, the start screen disables those two choices with the reason; it never guesses green.

### 2.6 The final report

Written once at the end (any reason) to `<state>/swarm/<id>/report.json`, `0600`, and recorded by digest in `SwarmReported`. Fields:
- **Accepted**: ledger tasks `done` with their evidence; commits landed on the integration branch; the merged pull request and deploy runs for Production; issues closed for Backlog.
- **Still open**: tasks not done, commits not landed, the review pull request for `needs_review`.
- **Cost**: tokens and price per member, with "not measured" members listed, and the total labeled partial when any is.
- **Time**: wall time, time paused, time members waited on the owner (from waiting events).
- **Sessions**: each member, its host, version, joined and exited times, and its exit reason.
- **Why it stopped**: the end reason, and the limit's value when a limit paused it.
- **Settings**: scope, mode, limits and the Production consent time.
- **Outside LangSpan**: member commits that reached the branch by another route.

The Value view reads report files as a source for cost per accepted change, with its denominator stated: accepted changes are landed commits (Land) or merged pull requests (Production). A run with unmeasured members contributes "partial" cost, never a total. Agent-written text (task titles, evidence, the lead's summary) is kept, labeled, and length-capped as in the ledger.

### 2.7 Threat model additions

- Elevation of privilege: Fully autonomous passes each host's bypass flag, only when the owner chooses it for that run; hooks and admission still run; protected changes stop at review.
- Tampering: the protected list and the gate come from the integration branch; the gate checkout's protected paths are compared with the base before a batch with a swarm landing runs; a swarm's commits can't change the rule they land under.
- Spoofing: Production merges use the owner's `gh` only from the owner's control pane process, never from an agent's command.
- Information disclosure: issue text from `swarm next` is untrusted data, never in the brief; the report is owner-only.
- Denial of service: time, spend and red-branch limits pause; `gh` calls are bounded.

### 2.8 Protocol and schema

- `SwarmStarted` gains `scope`, `mode`, `limits`, defaulting to Checks, Your settings and slice 2's cap, so earlier events replay.
- New commands `SwarmPause`, `SwarmResume`; events `SwarmPaused`, `SwarmResumed`, `SwarmReported`. Each gets a vector, a decision golden and an `authority` class (`Coordination`). The frozen decision check admits them; existing commands' goldens stay byte-identical, except the admission goldens' new paused case, which is a contract change for the owner's decision.
- The admission rule is a change to a protected contract: its golden cases change in the same pull request, with the old and new expectation recorded, as [engineering practice](../engineering.md) requires.
- `.langspan/land.json` gains `protected`; version stays 1, because an unknown key is refused today and an earlier build reading a file with `protected` refuses it. That is a compatibility break for that repository's earlier builds; the release notes say so (owner question f).

## 3. Pull requests, WIP limits and parallelism

| PR | Contents | Hot component | Depends on | Runs in parallel with |
| --- | --- | --- | --- | --- |
| S1 docs | ADR 0054 change for `protected` and the base comparison; threat-model rows; usage page; this plan | none | – | everything |
| S2 protected rule | `protected` in `land.json` parsing (`src/landing/gate.rs`), the swarm-landing check, the base comparison in the gate checkout, `protected_change`; this repository's list | none | S1 accepted | S3, S4 |
| S3 core run settings | `scope`, `mode`, `limits` in `SwarmStarted`; `SwarmBrief.scope`; pause and resume; the paused admission rule; vectors, goldens, properties | protocol | slice 3 Q2 | S2, S4 |
| S4 modes | bypass flags in `src/swarm/hosts.rs`, start screen choice and warning | cli | slice 4 R4 | S2, S3 |
| S5 stage driver | `src/swarm/run.rs`: checks-only gate run (`land --check-only`), land and production stages, review branch and pull request, `swarm next` | none | S2, S3 | S6 |
| S6 limits | time, spend, red branch; `gh` unavailable path | none | S3 | S5 |
| S7 report | `src/swarm/report.rs`, `SwarmReported`, `swarm report`, Value view source | cli | S5, S6 | – |
| S8 evidence | `docs/evidence/swarm-limits/`, `IMPLEMENTATION_STATUS.md` rows | none | S7 | – |

Waves:
1. S1.
2. S2, S3, S4.
3. S5, S6.
4. S7.
5. S8.

## 4. Test scenarios per unit (real things)

**S2, protected rule** (`tests/land/land_gate.rs`, real Git, a real daemon, a local bare remote):
- A member session commits a change to `tests/golden/x.txt` and runs `land`: refused with `protected_change` naming the path; nothing pushed; the remote's ref unchanged.
- The same change from a hand-started session lands as today.
- A change to the gate script, which `protected` doesn't list but `gate` names: refused.
- A batch with a hand-started change to a protected file and a swarm change elsewhere: the gate runs, and the comparison names no swarm commit. The same batch with the swarm commit also touching that file: refused.
- `land.json` on the candidate adds a weaker `protected` list: ignored, because the list is read from the integration branch.
- Mutation check: drop the reflog session check, and the hand-started case fails.

**S3, core:** pause refuses a member's write admission with the reason and admits a hand-started session's; resume restores admission; the lease property of section 2.4 over generated interleavings, with counts reported; replay equals decision.

**S4, modes:** with the fake hosts of slice 4, Your settings passes none of the bypass flags; Fully autonomous passes exactly one per host, and never the hook-trust, trust or worktree flags.

**S5, stage driver** (real Git, real daemon, a fake `gh` on `PATH` that records argv and replies from fixtures):
- Checks scope: all tasks done and a passing gate end the run with `checks_passed`, and nothing is pushed.
- Land scope: the run ends only when `git cherry` shows every member commit on the branch.
- Production scope: `promote --merge` is called once with `--match-head-commit`; a fixture reporting a required review keeps the run waiting and the view says so; a fixture deploy run's result appears in the report.
- Protected change: the run pauses, `ship` pushes `langspan/swarm-<id>`, the fake `gh pr create` gets a body whose agent text is in the labeled section, and the run ends `needs_review`, in all four scopes.
- Backlog: two scoped issues are given one at a time in WSJF order; an empty queue ends the run.

**S6, limits:** a time limit of 2 s pauses; a spend limit pauses after a fake usage read crosses it, and the line reads partial with an unmeasured member; a fake `gh` reporting a failing required check pauses with its name; `gh` missing disables both choices.

**S7, report:** golden `report.json` for each end reason; the Value view's cost per accepted change from two reports, one partial, shows the partial label.

**Acceptance evidence required by the ADR for slice 5** (S8, `docs/evidence/swarm-limits/`), each with the coordinator's event log and the report:
- A revoked worker permission: `dispatch worker-commit disable` during a run with a Codex member; its next unattended commit is refused.
- A full swarm (from slice 3's evidence, run again with the onboarding cap).
- A red integration branch pausing a run, and resuming after it turns green.
- A run that changed a protected test stopping at an open pull request, with the gate's base comparison shown.
- A production run waiting for required human review on the default branch.
- One Fully autonomous run, recorded in a real terminal, with the start screen's warning on screen.

## 5. Owner questions

- **(a) Default limits.** Recommended: time 2 hours, no spend limit unless set, stop on red on, scope Checks, mode Your settings.
- **(b) Who lands in a Land run.** Recommended: members land their own commits with `langspan land`, as hand-started sessions do; the stage driver only observes. Alternative: the stage driver lands every member commit when the ledger is done.
- **(c) This repository's protected list.** Recommended: the list in section 2.2, owned by the owner, with additions reviewed like a change to protected verification.
- **(d) New wire commands from a swarm.** Recommended: treat a run that adds a wire command like a protected change, so it stops at a pull request for the owner's decision on the contract.
- **(e) Spend.** Recommended: ship a measured spend limit labeled partial, and keep a hard bound for after the demonstration the ADR requires.
- **(f) `land.json` compatibility.** Recommended: keep version 1 and add `protected`, accepting that an earlier build refuses a file that has it; the alternative, version 2, makes every earlier build refuse every such file.
- **(g) Pause.** Recommended: pause refuses members' writes and commands with a fixed reason and lets reads and messages continue; no `SIGSTOP`.

## 6. Decided in this plan

- The protected rule is a declared list read from the integration branch plus the gate's own files, and the gate checkout's protected paths must equal the base's.
- A protected change stops every scope at a review pull request; Fully autonomous changes nothing about that.
- Production merges only through `promote --merge` from the owner's control pane process, at a head commit whose checks passed.
- Pause adds refusals only; leases are untouched.
- Spend is measured and labeled partial; no hard bound in slice 5.
- Reports are owner-only files recorded by digest; the Value view states their denominators.

### Critical files for implementation

- `src/landing/gate.rs` (`CONFIG_PATH`, `parse`, reading the gate from the integration branch, `unlanded`) and `src/integrate.rs` (the gate's spawn in the candidate checkout)
- `scripts/land-gate.sh` (`frozen_decisions`) and `scripts/frozen-decision-oracle.sh`
- `src/landing/promote.rs` (`statusCheckRollup`, `--match-head-commit`)
- `crates/langspan-core/src/swarm.rs` and the admission decision in `crates/langspan-core/src/admission.rs`
- `src/usage/turn.rs`, `src/usage/report.rs` and `src/value/ranking.rs`
