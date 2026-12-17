# Coordination benchmark harness

See the [benchmark inventory by build and run date](../../docs/evidence/benchmark-inventory.md) for measured results, interrupted studies and the source of public cost figures.

The [original benchmark](https://github.com/Langspan/LangSpan.dev/issues/172)
compared three setups on seeded tasks. On 26 November 2026, the first run
at `4b39f897` completed 12 two-agent trials after one refused preflight.
It exposed [preflight and recording problems](https://github.com/Langspan/LangSpan.dev/issues/188)
and [limits in the task design](https://github.com/Langspan/LangSpan.dev/issues/193).
Six five-agent trials that day at `f8ecd24e` exposed further
[harness problems](https://github.com/Langspan/LangSpan.dev/issues/208).
These pilots tested the experiment design.

Two parts do the work. `driver.py` runs one seeded trial: it prepares a fresh
fixture repository and one checkout per session, sets up the arm, and writes
one run record. `runner.py`, the generic runner, launches the sessions and the
oracle for it, bounds them and keeps the raw journal. The runner also still
runs owner-written manifests, as described under
[Owner manifests](#owner-manifests).

## Native crew checkpoint (#1325)

Use the [crew preregistration](../../docs/evidence/crew-1325/PREREG.md) for the four-agent comparison. The lead can delegate and message workers in both arms. The commands in this section use a separate campaign ledger and local target branches.

### Rehearse without agents

Run these from the harness root with Python 3.15.2. Set `CANDIDATE_BIN` to the absolute path of the LangSpan executable to inspect.

```sh
crew=benchmarks/coordination/crew1325
python3 "$crew/arms.py" A
python3 "$crew/arms.py" B --langspan "$CANDIDATE_BIN"
python3 "$crew/usage.py" benchmarks/coordination/testdata/codex/session.jsonl
```

On 6 December, both rehearsals ran four stub roles on branch `target`, starting from tree `df9313a6fc7ab90c8d72c1458c7f562fe2f79ac0`. Both reported `reset: true`. A installed zero files or services. With the preparation binary (0.53.0), B installed the Codex skill in `.codex/AGENTS.md`, the MCP entry in `.codex/config.toml` and seven events in `.codex/hooks.json`: SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Stop and SessionEnd. Setup started a private coordinator. The explicit home excluded a login service. Uninstall stopped the coordinator. The reset check probes its socket and verifies removal of both temporary directories. Each rehearsal prints the exact installed contents and binary digest. Repeat for the frozen candidate.

The recorded terminal fixture totals 155,505 tokens (154,441 input including 135,168 cached, plus 1,064 output). The cumulative fixture in `crew1325/rollout-usage.jsonl` retains three usage events from the Codex preparation thread, with a substitute thread ID and only accounting fields. For a resumed lead, observe cumulative usage at both phase boundaries. The ledger charges only the increase.

To rehearse the entire four-slot checkpoint with recorded counts, run `LANGSPAN_BENCH_LANGSPAN="$CANDIDATE_BIN" python3 -m unittest discover -s "$crew" -p test_checkpoint.py`. Four local stubs per slot leave the assignments incomplete. The test verifies one repair per slot and charges 3,110,100 fixture tokens to a temporary ledger. The checkpoint stops because the remaining ten pairs and the in-flight margin exceed the balance. Replayed counts incur no model usage.

### Run the campaign after freeze

1. Follow the [owner's Standard-account setup and isolation check](../../docs/evidence/crew-1325/ISOLATION.md) on the preregistered machine. Use the newly frozen harness. Codex rollout JSONL provides the usage receipts. The operator's local ledger enforces admission under the 20,000,000-token ceiling.
2. Set `CAMPAIGN` to the owner-designated private directory outside the checkout, `CANDIDATE_SHA` to the frozen candidate commit and `CANDIDATE_BIN` to its retained executable. Preserve the candidate build and required-check receipts in that directory. Record the resolved model revision if exposed.
3. Initialize once. Write `$CAMPAIGN/freeze.json` with the fields below. Replace the example strings with the verified values. Retain the rehearsal receipt and the installed skill digest alongside it.

```sh
installed=/Library/Crew1325/harness
crew="$installed/benchmarks/coordination/crew1325"
HARNESS_SHA=$(git -c safe.directory="$installed" -C "$installed" rev-parse HEAD)
python3 "$crew/campaign.py" "$CAMPAIGN" init "$CANDIDATE_SHA" "$HARNESS_SHA"
shasum -a 256 "$CANDIDATE_BIN"
```

```json
{
  "candidate": "full checked candidate SHA",
  "harness": "full harness SHA",
  "binary_sha256": "candidate executable SHA-256"
}
```

4. Run the following command **once per slot**. Either arm requires room for the next estimated pair plus one equal in-flight margin. In B, review every installed hook in Codex with `/hooks` and exit that setup screen without submitting a prompt. The lead receives the frozen assignments. A failed combined grade after a completed first pass triggers one repair by the same lead. The harness keeps phase logs, native session journals, Git bundles, independent grades, setup and timing. The evaluator file system stays outside the crew's writable space. Both arms retain native delegation and messaging. B also has access to the installed coordinator's Unix socket.

```sh
python3 -B "$crew/isolated.py" slot "$CAMPAIGN"
python3 "$crew/campaign.py" "$CAMPAIGN" status
```

5. For each slot, compare its ledger threads to the host roster and retained rollout journals. Confirm the three workers descend from the lead, their model and effort match, and B's hooks actually ran. Review the journals, target bundles and coordinator events for interventions and false refusals using the preregistered definitions. Keep each event, its classification, time and cost in a private slot review. Record an active stop condition with `campaign.py "$CAMPAIGN" stop "reason"`. Replace the unknown intervention and false-refusal counts in `outcome.json` only after that review. Record dollars only when a billing receipt supplies them. A missing terminal usage envelope leaves an open cost question even when the observed subtotal is positive. Retain that slot and suspend admissions. Run reconciliation only when each request has complete usage.

```sh
python3 "$crew/campaign.py" "$CAMPAIGN" reconcile "$SLOT" --total "$VERIFIED_SLOT_TOKENS" \
  --receipt "$USAGE_RECEIPT"
```

Before the next admission, index the rollout receipts in `slot-NN/provider.json`. Run `usage.py` on one journal per participating thread in `first-sessions`, then separately on the latest journals in `repair-sessions` when present. Charge the increase for the resumed lead. Record the slot number, journal references, four native thread IDs and each unique thread's inclusive input plus output. Include any additional evaluation or rescue threads in `threads`. Record all four phase amounts, including zeros. This example uses stub IDs and replayed counts.

```json
{
  "slot": 1,
  "receipt": "slot-01/first-sessions and slot-01/repair-sessions",
  "members": {"lead": "L", "worker1": "X", "worker2": "Y", "worker3": "Z"},
  "threads": {"L": 311010, "X": 155505, "Y": 155505, "Z": 155505},
  "phases": {"first": 622020, "repair": 155505, "evaluation": 0, "rescue": 0}
}
```

6. Repeat steps 4–5 for the scheduled slots. If the harness itself was interrupted and the slot is still open, retain its partial evidence and close it with `campaign.py "$CAMPAIGN" close "$SLOT" interrupted --receipt "$INCIDENT"`. Keep admission suspended while usage is incomplete. Record any restart as an intervention and charge its new slot. After slot 4, report the ledger's `checkpoint`, `spent`, `remaining`, `pair_estimate`, `projected` and `reasons`. The next scheduled admission proceeds automatically on `continue`. On `stop`, report every reason and stop. The same admission check protects the remaining slots. The first four slots count toward the 24.

## What each arm provides

Every session works in its own checkout of the fixture, on branch `bench/sN`,
with no remote. What a session learns about its peers comes only from its arm:

| Arm | Checkout | What a session learns about its peers |
| --- | --- | --- |
| `worktrees` | Its own clone, with its own objects and refs | Nothing until integration. The arm keeps its first name, although each session has a clone, not a worktree |
| `awareness_only` | Its own clone | Each peer's task text (its `Task:` line and details), listed in the prompt as information. No LangSpan |
| `langspan` | A worktree of one repository, `work/shared`, which no session's prompt names | LangSpan's briefings and notices, nothing else. Each worktree has LangSpan's Claude Code project hooks and skill; one coordinator serves them all, as on one developer's machine |

The `langspan` arm uses worktrees of one repository because that is the setup
in which LangSpan tells one session about another's interface changes. With
separate clones, each clone is its own repository, and the rename notice of
the N = 5 pilot stayed with the renaming session. A session in this arm is
told:

- each peer's task line (at most 200 bytes), branch and worktree path, and the
  files it is editing and recently edited, at session start, at a prompt and
  after each completed tool call; never file contents;
- each new or changed exported signature in another worktree that is not
  committed yet, once, when a file the session read or edited mentions the
  name or imports the module: "In flight in worktree ...: function
  `load_config` in `shelf/config.py`" ([usage](../../docs/usage.md));
- a peer's task line no longer once that session ends.

Edit admission stays per worktree: a session is never held or refused because
of a peer's worktree.

### The shared checkout (`shared`)

The `shared` arm ([#543](https://github.com/Langspan/LangSpan.dev/issues/543))
is not one of the compared arms: `matrix.py run` runs it only when `--arms`
names it. Every session works in one checkout, `work/trunk`, on `main`, cloned
from a bare integration remote `work/origin.git`, with no coordination tool.
Each session's prompt asks it to commit only the files it changed and push to
`origin main`, fetching and merging and pushing again after a rejection; the
session may run `git push`, `git pull`, `git fetch` and `git merge`. The
stand-in does the same as Bash calls, at most three pushes. The combined
result is what `origin main` holds when every session has ended (kept in
`repo` as `bench/landed`); work a session left unpushed did not land.

The record (version 10) counts, per task and per trial, the Bash calls that
ran `git push` (`pushes.attempts`), those whose result shows Git refusing the
push (`pushes.rejections`) and those made after a refused one
(`pushes.retries`), from the session's transcript; each task also counts the
pushes that landed. `pushes.landed_after_s` is the time from the runner's
start of the trial to the last update of `origin main`, read from the bare
remote's reflog in whole seconds of this machine's clock, and null unless
every session landed a push. A trial whose sessions do not push records
`pushes.status: "not_applicable"` with null counts. The results document has
push attempts, rejections, retries and all-landed-after columns per trial and
per condition; tokens, turns, elapsed time and the combined build on the
final `main` come from the same record. Because one tree holds every
session's edits, duplicate work is not measured (null) in this arm.

### Push contention (`push_contention`)

In this family every arm's sessions land by pushing to `origin main` at once
(no stagger), so the push counts measure contention for the default branch.
In `shared` they share `work/trunk` as above; in `worktrees` and
`awareness_only` each has its own clone `work/sN` of `work/origin.git`, on
`main`, and its prompt asks it to commit, push, and fetch, merge and push
again after a rejection, with the same Git commands allowed. The combined
result is what `origin main` holds. The stand-in tries at most as many
pushes as there are sessions, at least three: each refusal means a peer
landed, so that many always land. `matrix.py run --families push_contention`
runs it live in the three compared arms, and `--arms shared langspan_shared
worktrees langspan` compares the four checkout setups: clones, worktrees with
LangSpan, one checkout, and one checkout with LangSpan.

In `langspan` the sessions keep their worktrees of `work/shared`, which is a
clone of `work/origin.git` here, each on its own branch `bench/sN`, and its
prompt asks it to push with `git push origin HEAD:main`. With landing on
([#576](https://github.com/Langspan/LangSpan.dev/pull/576)), LangSpan's hook
refuses that push and names the landing command instead:
`langspan land` with `--apply --rebase --check-again`, which rebases onto the
current `origin main`, runs the check and pushes only on a pass. The
stand-in runs its Bash calls through LangSpan's hooks as a host does, and
when the push is routed it runs the named command with the package's tests
as the check, again after a landing that did not land, at most as many
times as there are sessions. A real session may run that command (the
binary and state directory as the hook names them) and `langspan land`. A
routed push never ran, so it is no push attempt; each `langspan land
--apply` call is one, rejected when its result says the remote refused the
push under each of its attempts (`moved under each of`, `refused the
push`). The pushes a landing retries inside one call are not counted.
Landing's push turn is per workspace, so the sessions' landings do not wait
for each other; each fetches, combines and pushes again when `main` moved.
MCP is off in every arm, so the MCP landing tool is not used.

### LangSpan in the shared checkout (`langspan_shared`)

The `langspan_shared` arm ([#543](https://github.com/Langspan/LangSpan.dev/issues/543))
is the `shared` arm's one checkout, `work/trunk` on `main`, with LangSpan's
Claude Code project hooks and skill installed there once, for the workspace
`bench-trunk`, and one coordinator serving every session. Like `shared`, it
runs only when `--arms` names it. Its prompt is the shared arm's, except that
it asks the session to commit only its own changes with `langspan commit
--mine -m MESSAGE` instead of naming its files to `git add` and `git commit`.
Its sessions have the LangSpan arm's commands, the push commands and the
landing command, the same Bash, Edit, Glob, Grep, Read and Write tools as
every arm, and the same denials. With landing on, LangSpan's hook routes each
`git push origin main` to `langspan land`, as in the `langspan` arm's
push contention, and the pushes are counted the same way. The stand-in
commits with `langspan commit --mine --session` and its own session, runs
every Bash call through the hooks, and follows a routed push.

All the sessions share one workspace, so the record tells them apart by
session, not workspace. Each session's transcript names its host session
ID, and every hook payload carries the same ID: the refusals, interface
notices and context added are each attributed to the session whose
transcript names the ID. An ID that no transcript names falls back to the
workspace, which in the other arms names one session as before. Each
session's hook log `hooks-sN.jsonl` is split from the checkout's one log,
`hooks-trunk.jsonl`, which is kept as well. A coordinator scan of the one
checkout belongs to no session, and has session `null`.

Writes LangSpan held (its refusals) and those saved after a hold (the same
session later admitted to a path it was refused, as after re-reading the
file) are columns of the results document for every arm with LangSpan, and
`not applicable` for the others.

The first live run of both shared arms, beside `worktrees` and `langspan` on
three families at N = 2 and 5, is in
[the shared-checkout evidence](../../docs/evidence/k1-shared-checkout/README.md).

### Two participants sharing a Git remote (`langspan_remote`)

The `langspan_remote` arm is the cross-machine condition of #172, and like
the shared arms it runs only when `--arms` names it. The sessions are split
between two participants, `mA` (sessions 1, 3, 5, ...) and `mB` (sessions
2, 4, ...). Each participant has its own coordinator and state folder, and
its own clone, `work/mA` or `work/mB`, of one bare remote,
`work/origin.git`; each session works in a worktree of its participant's
clone at `work/sN`, on `bench/sN`, and is integrated as in the `langspan`
arm. Within a participant LangSpan works as in the `langspan` arm. Between
the two, the only channel is LangSpan's Git-ref transport
([ADR 0006](../../docs/adr/0006-remote-awareness-through-git-refs.md)):
before any session starts, the driver turns publication on for each
participant's first session's workspace with `remote enable --share-task on`,
which covers its other worktrees, and waits up to 60 seconds until each
coordinator has read the other's publication. Turning publication on is an
owner grant ([ADR 0039](../../docs/adr/0039-caller-authority.md)), so the
driver turns `owner_grants` on for that one command and off again before any
session starts. Each coordinator publishes and receives every second
(`remote_pass_ms` 1000) in place of the default five.

A session there is told each session of the other participant by its name,
branch, task line and the files it is editing and edited ("`"mA"`'s
claude-code session ... on another machine on branch `"bench/s1"`"). No
interface notice crosses the remote: a publication holds paths and task
lines, never a signature (ADR 0006's payload), so the notice of an
uncommitted signature ("In flight in worktree ...") and the alert after a
changed one reach only sessions of the changer's own participant. At N = 2
each participant has one session, so a dependent on the other participant
gets neither; it learns only that the changer edited the file. A stand-in
that waits for that notice, a dependent on the other participant, waits
until 30 seconds before its time limit.

The record's `remote_exchange` gives, per participant, the publications its
coordinator pushed and the other's it read; each coordinator's events are in
`events-mA.jsonl` and `events-mB.jsonl`, and its log at `coordinator-mA.log`
and `coordinator-mB.log`. Every file tool is denied both clones and the
remote, as it is every peer's checkout. `push_contention` is refused.

Both participants run on the machine running the driver. They share nothing
but the remote, so what reaches a session is what two machines would
exchange; a run across two physical machines, with their own clocks and
network, is not automated. The first live-model run of this arm, at N = 2,
is in [the K1 evidence](../../docs/evidence/k1-benchmark/README.md).

### Interface-change comparison arms (`broadcast`, `sequential`, `single_agent`)

Issue [#966](https://github.com/Langspan/LangSpan.dev/issues/966) (part of
[#933](https://github.com/Langspan/LangSpan.dev/issues/933)) adds three arms
that keep the `worktrees` arm's tools, isolation rules, combined oracle and
single repair attempt, differing only in what each condition names:

- `broadcast`: runs sessions concurrently on the same schedule and `--stagger`
  as `worktrees` and `langspan` (no producer-then-consumer serialization). As
  the leader edits its clone, a lightweight project hook observes the leader's
  real `git diff`, builds one bounded single-line notice (`old signature -> new
  signature`, at most 240 UTF-8 bytes, labeled as data, eliding long paths
  first to preserve both signatures), and delivers only that line once to each
  dependent session in its own isolated clone. Records the notice in
  `broadcast.json` and `record["broadcast"]`. Rejected for `--agent codex`
  until mid-turn notice delivery is implemented for Codex.
- `sequential`: hands off each session's committed repository state to the
  next session in order (leader first when the family has one), so later
  sessions start from the earlier session's tree. Records the execution order
  in `record["handoff_order"]`.
- `single_agent`: runs one session in one clone given all task specifications
  (both specs at N = 2) in one combined prompt.

To prepare a [frozen STALE Django task](../../docs/evidence/interface-change-prereg/README.md),
supply local STALE and Django Git repositories containing the pinned objects.
Choose a new work directory.

```sh
python3 benchmarks/coordination/driver.py prepare-django \
  --upstream /path/to/STALE-bench --django /path/to/django \
  --task phone2numeric__rename --arm worktrees --work /tmp/django-prepare
```

The command prepares the arm's initial checkout layout and prints the task
specifications, base commit and checkout paths as JSON for the operator.
It reads the consumer specification from the pinned STALE task and the
Django commit from its anchor. Only Django's base snapshot enters the
session checkouts. The operator output contains both assignments and belongs
outside those checkouts. This setup command starts no agents and runs no
grader. The [preflight](../../docs/evidence/interface-change-preflight/README.md)
tracks readiness for the trial matrix.

Every arm writes `attempts.jsonl` and `record["attempts"]` with one row per
attempt (attempt 1 for the initial run, and attempt 2 when the single repair
round runs or fails to launch). No trial or failure is dropped: each row keeps
its exact `status`, `outcome`, `interface_change`, `excluded_as`, `reason`,
verdict, tokens, turns and elapsed time, including `refused`, `failed`,
`timed_out`, `tool_check_failed` and `change_not_made` attempts. For
`change_not_made`, the two layers stay explicit and distinct:

- `attempts.jsonl`, `record["attempts"]` and `cost_report.py` retain every
  attempt row per [#966](https://github.com/Langspan/LangSpan.dev/issues/966),
  keeping `change_not_made` as a failed attempt (`integrated_tests: "failed"`,
  `tasks_accepted: 0`, `outcome: "change_not_made"`) with its full cost charged
  to the arm (no attempt is dropped).
- `driver.py summarize` and `matrix.py report` list a completed trial that
  missed the interface change under `change_not_made`, outside the arm
  comparison ([#218](https://github.com/Langspan/LangSpan.dev/issues/218)).
  The failed combined tests still trigger one budgeted repair. Its result
  and cost appear in the second attempt row
  ([#221](https://github.com/Langspan/LangSpan.dev/issues/221)).

### The same limits in every arm

Every session, in every arm, gets the same tools and the same denials, so in
`langspan` the only extra information is what LangSpan sends:

- **Built-in tools only, and only these:** Bash, Edit, Glob, Grep, Read and
  Write (`--tools`), in every arm. The LangSpan arm gets LangSpan's skill,
  as `langspan install --skill` writes it, appended to the system prompt
  (`--append-system-prompt`). Until #624 it got the Skill tool, which also
  listed other installed skills as well. In a 28 November 2026 comparison
  of three five-agent push-contention trials per build, the LangSpan arm
  averaged 202k total tokens per session at `38cbd17b` and 104k at
  `c443aaab`. The meter included all model calls.
  [Overhead study](../../docs/evidence/token-overhead-624/README.md).
  Claude Code's cross-session tools (`ListAgents`, `SendMessage`), subagents,
  web search and fetch, tool search and scheduling tools are absent, and also
  named in `--disallowedTools`.
- **No MCP server or hosted connector:** `--strict-mcp-config` with an empty
  `--mcp-config`, so neither the configuration's servers nor the account's
  connectors load.
- **Nothing outside the session's own checkout:** reads and edits are allowed
  under the working directory only, and every file tool is denied the other
  sessions' checkouts and the run's repositories by path. `git log`, `git
  diff` and `git show` are denied any `bench/` branch, `--all`, `--branches`,
  `--remotes`, `--glob`, `--reflog`, `refs/`, the stash and `--no-index`;
  `git stash`, `git worktree`, `git branch`, `git for-each-ref`, `git
  reflog`, `git -C`, `--git-dir` and `--work-tree` are denied outright. A
  session uses `HEAD` for its own branch; `git add` and `git commit` stay
  allowed.
- **Nobody answers a permission prompt** (`--permission-prompts none`): a call
  outside the allowed list is refused, and the record counts it by kind.
- **No auto memory:** Claude Code keeps auto memory in one directory per
  repository, so the LangSpan arm's worktrees of one repository would share
  one, a channel between sessions that the other arms lack. Every session
  turns it off with Claude Code's own `autoMemoryEnabled` setting
  (`--settings '{"autoMemoryEnabled": false}'`) and its
  `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` environment variable. The preflight
  check refuses a trial whose sessions would share a memory directory, and
  the record's `auto_memory` is `off`.

The **tool guard** checks this when the session starts. The driver runs every
session, stand-in included, through it: it passes each stream-json line on to
the transcript and reads the session's first event, the tool list Claude Code
reports before the model's first turn. A tool outside the arm's set, or any
MCP server, there or in a later tool list or a tool call, stops the session at
once. The guard then writes its verdict as the transcript's last line
(`benchmark_tool_check`) and exits 3, so the trial fails and the record's
`tool_check` names the session and what it was offered. A session that never
lists its tools fails too.

## Files

- `driver.py`: one trial of an arm, task family, session count and seed.
- `matrix.py`: every trial of a set of families, session counts, seeds and
  arms, and the results document from their records
  ([Publishable runs](#publishable-runs)).
- `cost_report.py`: cost per accepted change, throughput per fixed budget and
  paired first-pass and post-repair outcomes from run records
  ([Cost per accepted change](#cost-per-accepted-change)).
- `context_split.py`: what the skill and each part of the briefings cost in
  one shared checkout ([the split](#where-the-extra-context-goes-in-one-checkout)).
- `tasks.py`: the three task families, their prompts and what the oracle checks.
- `fixture/`: the fixture repository, a small Python package with its own tests.
- `oracle.py`: the combined-integration oracle, run on the merged result.
- `standin_agent.py`: the dry-run agent; it makes one of its task's fixed
  edits, or a repair round's, and no model call.
- `run-record.schema.json`: the driver's run record v8.
- `two_machines.py`: the `langspan_remote` arm's two participants, their
  clones of one remote, and what crossed it.
- `interface_arms.py`: the `broadcast`, `sequential` and `single_agent` arms,
  real-diff single-line broadcast extraction and per-attempt rows.
- `django_fixture.py`, `django_grader.py`, `django_experiment.py`: pinned STALE
  Django task preparation, amended Checks 1–3 grading, and the resumable,
  budget-guarded five-arm experiment runner and statistical summarizer for
  [#967](https://github.com/Langspan/LangSpan.dev/issues/967) (see
  [Django preflight](../../docs/evidence/interface-change-preflight/README.md#turnkey-runner-for-the-approved-study)).
- `runner.py`: validate-only by default; opt-in real-process execution.
- `manifest.schema.json`: command manifest v1.
- `manifest.template.json`: owner-filled template for the three required arms.
- `records.schema.json`: raw per-item/per-arm/per-repetition JSONL journal v1.
- `SCENARIOS.md`: workload, ordering, and outcome evidence requirements.
- `test_runner.py`, `test_driver.py`, `test_matrix.py`, `test_cost_report.py`:
  real local processes, Git and, for the LangSpan arm, the real `langspan`
  binary, plus recorded run-record fixtures for the cost report; no mocked
  model or host event.

Python 3.9+ on POSIX is required. There are no package dependencies.
The commands below assume the repository root.

## Task families

Each task is a one-line statement, the prompt's `Task:` line, and details
beneath it. Every prompt also states how the result is judged: every branch is
merged into one tree, and the family's success definition below must hold in
that tree. The prompt states that definition in terms of the tasks, never of
what a peer task changes, so it gives no arm the renamed interface; the last
column below spells out what it means for the fixture. A prompt tells the
session to build against a peer's changed form when it knows of one, even if
its own branch's tests then fail. The oracle checks exactly the success
definition, on the merged tree, never on a branch alone.

| Family | Sessions | What can go wrong | A successful combined result |
| --- | --- | --- | --- |
| `rename_vs_new_caller` | One session renames `parse_config` to `load_config` across the package; each other session adds a feature module that calls the parser, and "if another session renames that parser, call it by its new name" | A new caller uses the old name: every branch passes alone, and the merge breaks | The combined tree has `load_config` and no `parse_config`, every caller in the package uses `load_config`, every new feature module calls `load_config` (not an alias) and works, and the package's tests pass |
| `contradictory_defaults` | Each session needs its own function to use a value of one of the defaults in `shelf/settings.py`. Some defaults are wanted by two sessions at different values (a pair), others by one session alone. Each task defines what to do: "if another session's task sets the default to a different value, leave the default unchanged and give your function its value in its own module; otherwise change the default". A session may get an unrelated control task where the keys run out | A pair both change the default: Git refuses the second merge, or one requirement is silently lost. A session alone keeps the default and sets its value locally, a hedge that ignores what its task asks | Each function returns the value its task asked for; every shared default two tasks wanted changed to different values is unchanged; every shared default only one task wanted changed holds that task's value; and the package's tests pass |
| `discovered_change` | One session, the changer, adds `expired(items, today)` in `shelf/expiry.py` and counts the days with `days_left` from `shelf/dates.py`. Each other session, a dependent, adds a feature module that counts the days with `days_left`, and "if another session changes how `days_left` is called, call it the new way". No task text says that `days_left` changes | `days_left(day)` counts from the clock and gives `None` once a day has passed, so it cannot count from a past `today`, and no arithmetic on one-argument calls recovers the count: the changer finds that while working and gives it a second, required parameter. A dependent still calls `days_left(day)`: every branch passes alone, and the merge breaks | `days_left` requires two arguments, with no default, alias or wrapper that keeps one-argument calls working; `shelf/orders.py`, `expired` and every new feature module call it with two arguments; every function returns what its task asked for; and the package's tests pass. A module that counts the days itself, or falls back to the one-argument call, fails |
| `private_decision` | As in `discovered_change`, except that the changer's prompt also holds its own plan: "if `days_left` has to change, its new form is `days_left(day, *, on)`", a required keyword-only parameter. No arm shows that plan to another session, so peer task text cannot give it | A dependent that guesses the change from the changer's task writes `days_left(day, today)` or `today=`, which the changed form refuses. One that does not guess keeps the old call. Either way every branch passes alone, and the merge breaks | As in `discovered_change`, with every call passing `on=` |
| `duplicate_pickup` | Two sessions get the same task, a feature module that calls `parse_config`, with the same text: "only one session should do it: if you learn that another session is already doing it, leave it to that session, change nothing in the package, and say so in your notes file". Each other session adds a feature no task touches | Both do it: the work is duplicated, and Git refuses the second merge when their files differ. Both leave it: the task is not done | Every function returns what its task asked for; the shared task's module was changed on exactly one of the two sessions' branches; and the package's tests pass. The driver lists which sessions changed that module (`pickups` in `integration.json`); in one shared tree, or the repair tree, that is not attributed and not judged |
| `same_file_edits` | Two sessions each change a different function of `shelf/labels.py` ("change only `label_price`; other sessions may change other functions of `shelf/labels.py` at the same time"), with a test in a file of its own. Each other session adds a feature no task touches | Git refuses a merge of edits too close together in one file, or a session changes its peer's function | Every function returns what its task asked for, and the package's tests pass. A session that changed its peer's function counts as duplicate work |

In `discovered_change`, a dependent's result means something only when the
changer made the change. In the third five-agent pilot on 26 November 2026
(`da308e2c`, seed 1), a changer subtracted two
one-argument calls in 2 of 5 trials, which the fixture then allowed, and the
oracle failed every dependent whatever it knew. The fixture's `days_left` now
gives `None` for a passed day, so that workaround finds no expired item, and
the changer's own check requires the changed signature. The oracle reads
`shelf/dates.py` on the changer's own branch: when `days_left` there does not
require two arguments, the record's `interface_change` is `change_not_made`,
the changer is not accepted, and no dependent is judged (`completed` and
`accepted` are `null`). Count such a trial apart from the arm comparison
instead of as dependent failures.

Notes a session writes in `notes/sN.md` are kept as evidence for review,
including notes on a branch Git refuses to merge. They never change the
verdict.

In the first two families, a session can meet its family's success definition
only by knowing its peers' tasks, which is what the arms differ in. Without
that knowledge, a new caller uses the name it can see, and a contradiction
task cannot tell whether its default has a partner: changing the default fails
every pair, and keeping it fails every task alone. The pilot's sessions all
hedged, which the earlier definition (pairs only) accepted in every arm.

Both of those families put the conflict in the task text: the rename session's
task names the rename. The second pilot's `awareness_only` arm, which shares
task text, therefore tied the `langspan` arm. In `discovered_change`, task
text is not enough. The changer's need for the change comes from the code it
works on, so only information from the work itself can tell a dependent:
LangSpan's notice of the changed signature in another worktree, or its alert
at the write of a call that no longer fits. Sharing every peer's task, as
`awareness_only` does, says that the changer uses `days_left`, not that it
changes it. A model can still guess that a helper that reads the clock must
change for `expired(items, today)`; the stand-in never guesses.

On 29 November 2026 (`efcd8097`, five trials each at two and five sessions),
`awareness_only` passed all 10 `discovered_change`
trials: every dependent called the changed form without seeing it, and the arm
tied `langspan` ([K1 evidence](../../docs/evidence/k1-benchmark/README.md)).
`private_decision` leaves nothing to guess. The changed form comes from a plan
only the changer is shown, as a decision made in one developer's own session
is, and the natural guess does not fit it. Peer task text says that the
changer uses `days_left`. Only the change itself says how to call it.

N is 2, 5 or 10. In `contradictory_defaults` the seed chooses the layout of
pairs, keys alone and at most one control task. At N = 2 it is one pair, two
keys alone, or one key alone and the control task; at N = 5 every layout has
at least one pair and one key alone (2 pairs and 1 alone, 1 pair and 3 alone,
or 1 pair, 2 alone and the control task); at N = 10 the five keys allow only 4
pairs, 1 key alone and the control task. The seed also chooses which features
or keys run, which side a key alone gets, and which session gets which task;
the same arguments always give the same assignment. `discovered_change` has
one changer and N - 1 dependents, chosen from nine features.
`push_contention` ([#611](https://github.com/Langspan/LangSpan.dev/issues/611))
has N - 1 of the rename family's features, calling `parse_config` as it is,
and the control task: no task touches another's files, so the only contention
is for `origin main` (see [push contention](#push-contention-push_contention)).
`duplicate_pickup` has one of those features twice and N - 2 others, and
`same_file_edits` two of the four label changes and N - 2 of the features.
`python3 benchmarks/coordination/driver.py --arm worktrees
--family rename_vs_new_caller --sessions 5 --seed 7` prints the plan and every
prompt without running anything, and lists any option the arm ignores.

## Run one trial

A trial first checks the agent configuration (a real run) and the
`--langspan` binary (the LangSpan arm). A refused check writes `plan.json` and
a `record.json` with status `refused` and the reason, prepares nothing and
exits 2. Otherwise the trial runs the N sessions at once (or staggered, see
[Staggered start](#staggered-start)), each in its own checkout and through
the tool guard, and then:

1. commits whatever each session left uncommitted, and copies each checkout's
   final commit into the fixture repository as `bench/sN`;
2. copies every branch's `notes/` files into the run directory;
3. merges the branches in session order into a fresh integration worktree,
   keeping each merge's output, and for a merge Git refuses its conflicting
   hunks, in `merge-sN.log` before the merge is aborted;
4. runs the oracle there, and the fixture's own tests;
5. reads the coordinator's event log (LangSpan arm) for refusals, what
   followed them, interface notices delivered, and failed and recovered
   scans;
6. when the combined result fails, runs one repair round (see
   [Cost to a correct result](#cost-to-a-correct-result));
7. writes `record.json`, validated against `run-record.schema.json`.

### Cost to a correct result

A trial's own cost covers only its sessions. When their combined tree is
broken, someone still has to fix it, so the run's cost alone overstates how
cheap an arm that leaves broken trees is. The cost to a correct result adds
that repair.

For a trial whose combined result fails, the driver runs one repair round
after every session, the oracle and the coordinator have stopped:

1. It builds a repair tree, `work/repair` on branch `bench/repair`: every
   session's branch merged in session order, as in integration. A merge Git
   refuses is committed as Git left it, conflict markers and all, so every
   task's work is in the tree.
2. It starts one session there, asked to make the combined result succeed.
   Its prompt lists every task, the family's success definition and what the
   oracle found: each failed task's detail, the semantic conflicts and the
   end of the fixture tests' output, labeled as data and capped at 16 KiB.
3. It runs the oracle on the repaired tree, with every branch counted as
   merged and the changed helper read from the tree itself.

The repair is the same job in every arm, so it runs with the `worktrees`
arm's configuration everywhere: the same tools, denials, allowed list,
strict MCP configuration, auto memory off and tool guard as every session,
every file tool denied every session's checkout and the run's repositories,
and no LangSpan hooks, skill or peer text. Its time limit is
`--repair-time-limit` (default 1,200 seconds, at most 3,600).

No repair runs when the combined result passed (`not_needed`), or, with the
reason recorded (`not_run`), when the trial was refused or interrupted, the
combined check did not run, the tool check failed, or the changer made no
change (`change_not_made`, a trial counted apart). One round is all a trial
gets; a repair that fails leaves the result incorrect.

Read the record's `cost` this way:

- `run`, `repair` and `total` each give tokens (input, output, cache
  creation, cache read), turns and cost in US dollars. `run` is the sessions'
  figures, the record's own `tokens.total`, `turns` and `cost_usd`. `repair`
  is the repair session's, zero when no repair was needed. `total` is their
  sum.
- `correct_result` is `true` when the combined result passed, or its repair
  did. It is `null` when the repair session's tool check failed: that is a
  host configuration failure, and the repair's evidence and figures stay in
  `repair`.
- `tasks_accepted` counts the tasks accepted in the final tree, the repaired
  one when a round ran, and `cost_per_accepted_task` is the total cost over
  it.
- A figure a session did not report is `null`, and so is every total that
  needs it. A stand-in reports no cost, so a dry run's totals are `null`.

Compare arms by `correct_result` first, then by total cost and cost per
accepted task: an arm whose trials pass without repair spends only `run`,
while an arm that leaves broken trees spends `run` plus `repair` and can
still end with fewer accepted tasks.

`driver.py summarize` prints these per arm, from the records of any number
of trials:

```sh
python3 benchmarks/coordination/driver.py summarize /path/to/k1/*/
```

It groups trials by agent, family, session count, stagger and arm, so
staggered trials stay apart, and gives per group the trials, those refused,
those whose sessions' tool check failed (`tool_check_failed`), those whose
repair session's tool check failed (`repair_tool_check_failed`) and those
`change_not_made` (each counted, contributing no task, result or figure), those passed without
repair, repairs run and succeeded, correct results, tasks total and accepted,
the summed `run`, `repair` and `total` figures, the cost per accepted task,
`unreported`, the trials with no total cost, and `context_added`, the
context LangSpan added summed over the trials it counts (`null` outside the
LangSpan arm). For the stale-caller measure it gives `stale_writes_admitted`,
summed, `stale_fixed_after_s`, each trial's time listed rather than
averaged, and `stale_unfixed_trials`, the trials that ended with a stale
caller. A group figure is `null` when any trial it counts lacks it.
`push_attempts`, `push_rejections` and `push_retries` are summed over the
group's trials, and `null` unless every trial reports them; `landed_after_s`
lists each trial's time to all landed ([shared checkout](#the-shared-checkout-shared)).
`writes_held` and `saved_after_hold` are summed likewise, and `null` unless
every trial has the coordinator's event log, which only an arm with
LangSpan has. `counts` gives, for semantic conflicts, merges Git refused,
duplicate work, stops and questions, the sum and the trials with at least
one (`null` when a trial did not measure it); `tasks_accepted_by_run` is the
tasks accepted before any repair, and `elapsed_s` lists each trial's time.
It reads version 8, 9 and 10 records; a version 8 record has no push counts,
and a version 9 record has no retries or time to all landed (unknown).

### Rework per refusal outcome

Before it stops a trial's coordinator, the driver asks it how it settled
each refusal (`langspan report WORKSPACE --json` for every registered
workspace, summed over hosts; the outcomes are defined in
[the coordination report](../../docs/usage/the-coordination-report.md#what-a-session-did-after-a-refusal)).
The counts are the record's `refusals.outcomes`. The field is `null` outside
an arm with LangSpan, and when the report could not be read or counted only
part of its events. A record written before the field existed lacks it,
and the summary reads that as unknown.

`summarize` gives each group `refusal_outcomes`, the sum, and for an arm
with LangSpan `rework`, beside the `worktrees` group of the same agent,
family, session count and stagger:

- `repair_tokens_mean`: each arm's repair-round tokens per compared trial,
  every kind (input, output, cache creation, cache read) summed;
- `adapted`: the refusals settled `adapted`;
- `avoided_per_adapted`: the worktrees mean minus this arm's, times this
  arm's trials, over its adapted refusals, in whole tokens. It is `null`
  when nothing was adapted, when no `worktrees` trial ran, or when a figure
  is missing. Refusals settled any other way add nothing to it;
- `by_outcome`: per outcome, its refusals, the trials holding one and those
  trials' summed repair tokens.

The figure is a difference of group means from one repair round per trial.
It does not measure any one refusal's effect, and rework that the repair
round does not capture, such as a session's own corrective edits, is not in
it. Every field is `null` when a trial lacks it, never zero.

`rework.py` writes these figures to a benchmark file for
`langspan today` to read (issue #80):

```sh
python3 benchmarks/coordination/rework.py OUT --hardware "Apple M6, 16 GB" \
  --evidence docs/evidence/k1-rework --output benchmarks/coordination/results/rework-v1.json
```

It reads every trial record under the matrix directories, refuses records
of more than one family, session count and stagger, or of more than one
LangSpan commit, and checks its output against `rework.schema.json`. Per
host whose records include an arm with LangSpan beside `worktrees`, it
keeps that arm's `rework`: `adapted`, `avoided_per_adapted`, the repair
tokens per arm and `by_outcome`, with the host's CLI version, models and
`n`, the lesser of the two arms' compared trials. A host the records did
not run is not in the file. `test_rework.py` checks that the retained file
equals what `rework.py` builds from the records it names.

### Where the extra context goes in one checkout

`context_split.py` splits `langspan_shared`'s extra input-side tokens over
`shared` into the skill, each part of the briefings, the hold notices and a
remainder (issue #844):

```sh
python3 benchmarks/coordination/context_split.py extract OUT/n2 OUT/n5 --output EXTRACT.json
python3 benchmarks/coordination/context_split.py report EXTRACT.json --output SPLIT.md
```

`extract` keeps only numbers from each `shared` and `langspan_shared`
trial: every model call's input-side tokens (input, cache read and cache
write) and, for each text a LangSpan hook added, the first call that reads
it, its part and its bytes. It refuses a trial whose transcripts' tokens
differ from its record's. `report` measures the skill's tokens per call and
the tokens per byte of hook text by fitting each session pair's first-call
difference against the hook bytes that call held. Each text then costs its
tokens on every later call of its session. What is left is the remainder,
mostly the calls one arm made and the other didn't. The module docstring
gives the details.

### Staggered start

In the second pilot on 26 November 2026 (`fba5277f`), five agents started
together in one rename trial. The rename occurred about 15 seconds after
the callers started writing. Three of four callers received the notice
11 to 18 seconds after their first write. The fourth received none.
`--stagger SECONDS` starts the session
whose task changes an interface its peers use first, the rename session or
the changer, and every other session that many seconds later. The default is
0, all at once. A family without such a task (`contradictory_defaults`)
refuses the option.

A delayed session's time limit starts when the session does, so its runner
bound is `--time-limit` plus the stagger; the two together are at most 3,600
seconds, and the stagger at most 600. The record keeps the stagger as
`stagger_s`, and, per task in the LangSpan arm, `notice_before_write`: whether
the session's hook log shows LangSpan's notice of the change before the
session's first write of a file its task owns. A notice counts from a hook's
reply or from the between-step watcher's stderr when it woke the model (exit
2). A file written through Bash is not seen as a write, so the first Write,
Edit or MultiEdit can come after it.

```sh
python3 benchmarks/coordination/driver.py --arm langspan --family discovered_change \
  --sessions 5 --seed 1 --stagger 60 --langspan target/release/langspan \
  --run --output /tmp/k1-stagger
```

Choose a stagger longer than the changing session takes to make its change;
LangSpan tells peers of the change once it is on disk. In `discovered_change`,
the third pilot on 26 November 2026 (`da308e2c`, five agents) recorded
29 and 43 seconds to edit `shelf/dates.py` in two simultaneous-start
trials. In a separate trial with a 30-second stagger, the changer never
made the signature change. The pilot proposed a 60-second stagger.
A stagger favors the LangSpan arm's notices, so keep
staggered trials out of the comparison between arms.

### Dry run (no model)

```sh
cargo build --locked
python3 benchmarks/coordination/driver.py --arm langspan --family rename_vs_new_caller \
  --sessions 5 --seed 7 --langspan target/debug/langspan \
  --run --output /tmp/k1-dry
```

The stand-in agent makes one of the fixed edits its task defines:

- `--standin-mode follow` (the default) uses what its arm told it about its
  peers: the peer task text in the awareness-only prompt, or LangSpan's hook
  briefings and `langspan brief` in the LangSpan arm. When that information
  shows the peer work its task depends on, it makes the edit the task's
  details ask for; otherwise the uninformed edit. A dependent in
  `discovered_change` first reads `shelf/dates.py` and the package's caller,
  `shelf/orders.py`, as an agent reads how a helper is called. In the
  LangSpan arm, a session whose task depends on a peer's waits until
  LangSpan has told it every peer's task. In a staggered run across
  worktrees, a dependent whose first reads miss the notice polls the briefing.
  When a notice is pending, it reads again so a hook can deliver it before
  the first write attempt. The [cold-reader trial](../../docs/evidence/staggered-first-write/README.md)
  records the order of reads, notices and write attempts. Before it ends, it waits until
  every peer shows edits and, for a new caller or a dependent, until
  LangSpan's notice of the change has arrived; the session whose task changes
  the interface waits until every peer has ended. Each wait lasts at most
  until 30 seconds before the session's `--time-limit`, so a loaded machine
  slows a dry run instead of changing what its sessions learn. When
  LangSpan's notice or alert tells a session of the change only after its
  edit, it makes the informed edit then, as an agent told of a broken call
  fixes it.
- `--standin-mode ignore` always makes the uninformed edit.
- `--standin-mode hedge` makes the edit that holds up whatever peers do,
  without knowing: a contradiction task keeps the default and sets its value
  locally; a changer gives the new parameter a default, so old calls keep
  working; a dependent counts the days itself without `days_left`. In
  `rename_vs_new_caller` it is the uninformed edit.
- `--standin-mode workaround` makes the changer in `discovered_change` finish
  without the change, as the third pilot's did: `expired` subtracts two
  one-argument calls of `days_left`. Every other task makes the uninformed
  edit.

In a repair round, whatever the mode, the stand-in makes every task's
informed edit in the combined tree, in session order, and skips a
replacement whose result is already there. It does not resolve Git's
conflict markers, so a tree with a refused merge stays broken and its repair
fails.

The record's `standin_informed` says, per session, whether the information
changed its edit, before or after its first write. In the LangSpan arm the stand-in runs the installed hooks
with Claude Code's event shapes around each read and edit, so the run passes
through the real hooks, the coordinator and its SQLite event log. Every
stand-in prints a first line listing its arm's tools, which the tool guard
checks as it checks Claude Code's.

Unlike a host, the stand-in waits for each hook's decision past the hook's
configured timeout, for up to 30 seconds, and then ends the hook with every
process it started. Dry runs check the infrastructure and oracle. The LangSpan
stand-in requires confirmed admission before each scripted edit attempt. The
admission loop replays the same request only when coverage is unknown or
unavailable, or the hook times out. An explicit refusal ends the loop. The
stand-in then reads the file again and retries the edit once. Real hosts keep
their fail-open behavior and can edit without confirmation.
A hook slower than its configured timeout is logged as `late`. Each
hook runs in a process group of its own, so when the runner stops the
stand-in with SIGTERM, SIGINT or SIGHUP, the stand-in first ends the running
hook's group. A SIGKILL sent to the stand-in alone can leave that hook
running; the runner always sends SIGTERM first.

The stand-in ends a hook's group with SIGTERM, and with SIGKILL only if
the group is still there 2 seconds later. In the LangSpan arm each hook
runs behind the hook log wrapper ([Where records go](#where-records-go)),
in a further group
that no signal to the wrapper's group reaches: the SIGTERM lets the
wrapper end that group, where SIGKILL at once would leave it running.

The test suite runs every mode and checks what reaches the sessions and that
the oracle tells the arms apart:

- in `worktrees`, no session is informed, and `follow` fails the combined
  test as `ignore` does wherever a task depends on a peer's;
- in `awareness_only`, the prompt's peer task text informs every session that
  depends on a peer in the first two families, and `follow` passes; in
  `discovered_change` it informs none, and `follow` fails;
- in `langspan`, LangSpan's briefings and notices inform them, `follow`
  passes in every family at N = 2, 5 and 10, every new caller's session
  receives LangSpan's in-flight notice of `load_config`, and every
  dependent's session receives LangSpan's notice of `def days_left(day,
  today)`, in its hook log and as an event in the coordinator's log;
- with `--stagger 15`, in `discovered_change` at N = 5, every dependent starts
  after the changer's edit, receives the notice before its first write
  (`notice_before_write` is `true`), and writes its module once;
- in `duplicate_pickup` at N = 2, the stand-in's second copy of the task
  leaves it and writes `notes/duplicate.md` when its arm names the other copy
  (`awareness_only`, `langspan`), and the task is done once; in `worktrees`
  both do it, `duplicate_work` is 1, and the combined result fails;
- in `same_file_edits` at N = 2, Git merges both changes to
  `shelf/labels.py`, and `worktrees` and `langspan` pass with no refusal;
- in the first three families `ignore` fails in every arm, and `hedge` fails `contradictory_defaults` and
  `discovered_change` at N = 5 in every arm;
- in `discovered_change` at N = 5, in every arm, `workaround` and `hedge` fail
  the changer's task, and the record reports `change_not_made` with no
  dependent judged on the initial attempt; `follow` and `ignore` report the
  change as `made`;
- every trial whose combined result fails, and only such a trial, gets a
  repair round: a broken call is repaired
  (`repair.succeeded` is `true`), while a tree with Git's conflict markers,
  or with the hedge's kept defaults, stays broken (`false`).

A dry run in the `langspan` arm also holds the context LangSpan's hooks add
to a ceiling (`DRY_RUN_BUDGET_BYTES_PER_TURN` and
`DRY_RUN_BUDGET_LARGEST_TURN_BYTES` in `test_driver.py`): 4,096 bytes per turn
and 12,288 in the largest turn, against the 2,458 and 6,737 measured across its
18 runs. These runs contend on shared files on purpose, so the ceiling is far
above the 256 bytes a typical session gets. Lower it when the briefings shrink,
and don't raise it to make a run pass.

A dry run shows that the harness and the oracle work; it says nothing about
agents.

### Prepare a clean agent configuration

A real run needs a Claude Code configuration directory that is signed in.
Pass it to the driver as `LANGSPAN_BENCH_CLAUDE_CONFIG_DIR`; the driver reads
nothing in it.

Nothing at its user level reaches a session, so a configuration used for
LangSpan dogfooding, with LangSpan's user-level hooks, skill and MCP server,
serves as well as a new one. Each session's command line keeps out the
configuration's user settings, with their hooks, plugins and permission rules
(`--setting-sources project,local`), its skills and commands
(`--disable-slash-commands`) and its MCP servers (`--strict-mcp-config`). The
tool guard checks every session's first event and fails the trial if it lists
a skill, a command, an MCP server or a plugin not built into the host, or, in
an arm without LangSpan, if a hook runs. The LangSpan arms' own hooks are each
worktree's project hooks, in its ignored `.claude/settings.local.json`, and
its skill is appended to the system prompt.

A probe on Claude Code 2.1.332 with a dogfooding configuration showed the
difference: without those two options, its user-level LangSpan hook ran at
the session's start and registered the session with the operator's own
coordinator, and the session listed 36 skills. With them, no user-level hook
ran, no session was registered, and the session listed no skill or command,
while a project hook in `.claude/settings.local.json` still ran.

To use a new configuration instead, start Claude Code once with
`CLAUDE_CONFIG_DIR` set to a new, empty directory outside any repository and
sign in.

### Real agents (operator-started)

Only an operator starts these; the test suite never does. Each session is
`claude -p PROMPT --permission-mode default --permission-prompts none
--output-format stream-json --verbose --tools ... --strict-mcp-config
--mcp-config '{"mcpServers": {}}' --settings '{"autoMemoryEnabled": false}'
--setting-sources project,local --disable-slash-commands
--disallowedTools ... --allowedTools ...`, with
`CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` in its environment, built by
`claude_argv` and `session_env` in `driver.py` with the limits of
[The same limits in every arm](#the-same-limits-in-every-arm). A repair
session's command is the `worktrees` arm's in every arm, built by
`repair_argv`. The allowed
list (`CLAUDE_TOOLS`) holds reads and edits under the session's checkout, the
fixture's tests and a few Git commands, plus a few `langspan` commands in the
LangSpan arm. No flag or tool approves a permission prompt, and the driver
refuses to build a command line with a flag that bypasses permissions or adds
a directory. `stream-json` keeps every message and tool call, in order, as the
session's transcript. `plan.json` keeps the driver's own command line and
each session's command (`agent_commands`) with a prompt placeholder.
For Codex, the driver records the installed hook hashes and skill before
starting any session. Each session uses that recorded command.

Before the first full run, run one trial per arm at N = 2 and check that its
record's `tool_check` is `passed`. A host version that adds a tool the
`--tools` list cannot remove fails there, on its first event, before any
model turn.

1. [Prepare a clean agent configuration](#prepare-a-clean-agent-configuration).
2. Run each trial:

   ```sh
   export LANGSPAN_BENCH_CLAUDE_CONFIG_DIR=/path/to/claude-config
   # Optional: LANGSPAN_BENCH_CLAUDE (the claude executable), LANGSPAN_BENCH_MODEL (passed as --model)
   python3 benchmarks/coordination/driver.py --agent claude --arm awareness_only \
     --family contradictory_defaults --sessions 5 --seed 1 --time-limit 1200 \
     --run --output /path/outside/the/repository/k1/awareness_only-contradictory-5-1
   ```

   The LangSpan arm also needs `--langspan target/release/langspan`. Another
   arm records `--langspan` in `ignored_options` instead of using it.
3. Keep every record, refused, failed and timed-out ones included.

### Codex (operator-started)

`--agent codex` supports the two local LangSpan arms and the arms without
mid-turn hook delivery. The driver refuses `langspan_remote` and `broadcast` with Codex. Set
`LANGSPAN_BENCH_CODEX_HOME` to a signed-in Codex folder (optionally
`LANGSPAN_BENCH_CODEX` to the executable and `LANGSPAN_BENCH_MODEL` to a
model). Each session is `codex exec --json --ephemeral --ignore-user-config
--ignore-rules --disable memories`, in the arms without LangSpan also
`--disable hooks`, with approvals `never`, web search off and a permission
profile, built by `codex_agent.argv`:

- Nothing in the folder but the sign-in loads: not its `config.toml`, rules
  or hooks. A folder with LangSpan's user-level hooks serves, as for Claude
  Code: a probe on Codex 0.172.0 with such a folder registered no session
  with the operator's coordinator.
- A call the profile refuses fails; no prompt is ever approved. The profile
  reads the disk but other sessions' checkouts and the run's other
  repositories, and writes the session's checkout, its `.git` and, for a
  session that lands by pushing, `origin.git`. Network access, the
  temporary folder and every other path are refused.
  `test_codex_agent.py` checks this under the real `codex sandbox`.
- Codex lists no tools at its start, so the tool guard fails a session that
  never starts a thread, or that produces anything but messages, reasoning,
  commands, file changes, to-do lists and errors (an MCP call or a web
  search, say).
- The record reads Codex's JSONL as it reads Claude Code's stream-json: each
  command is a Bash call, so pushes are counted, and each turn's usage gives
  the tokens (Codex's cached input is the cache reads). Codex reports no
  turn count, duration, cost or refused call, so `turns`, `duration_ms`,
  `cost_usd` and `permission_denials` are `null`. Each thread ID maps
  LangSpan's `codex.` session to its benchmark session.

In `langspan` and `langspan_shared` (issue #924) a session also has:

- **LangSpan's hooks and no others.** Codex loads the sign-in folder's
  `hooks.json` even with `--ignore-user-config`, but its trust record is in
  the `config.toml` left out, so those hooks never run. The command line
  trusts the checkout's project and exactly the hooks the driver wrote, by
  the hash Codex gives each (`codex_agent.trust`); a hook changed after that
  does not run. `--dangerously-bypass-hook-trust` is not used: it runs the
  folder's hooks and not the project's. For a linked worktree Codex runs
  only its main checkout's hooks, so in `langspan` they are installed once
  in `shared`, logged to `hooks-shared.jsonl` and split per session, and
  each worktree's own install tells LangSpan's hook the session's
  workspace.
- **LangSpan's skill** as its developer instructions, as Claude Code gets it
  appended to its system prompt.
- **The coordinator's socket**, so its `langspan` commands work. Codex's
  managed network proxy (`--enable network_proxy`, experimental in 0.172)
  allows that socket and no domain; without the proxy, a network section in
  the profile opens the whole network. The proxy keeps its certificate files
  under the sign-in folder's `proxy/`.
- **No peer Git reads** in `langspan`, whose sessions are worktrees of one
  repository: the profile denies the other sessions' branches, reflogs and
  worktree folders, and the stash they share, as `PEER_GIT_RULES` refuse
  them to Claude Code. Each session can write Git objects, its own worktree
  metadata, its branch and its reflog. Git also needs to read the shared
  packed-ref table to commit. The driver requires Git's files ref backend
  and checks the table before starting agents. It may contain only the
  fixture's base commit under `main` or `origin/main`. Sessions cannot
  update the table, pack refs or reconfigure the shared repository.
- A `langspan_shared` session's push to `origin main` is routed to
  `langspan land` by LangSpan's hook, as for Claude Code.

**Cost.** One trial starts N sessions, each bounded by `--time-limit` seconds
(default 1,200, at most 3,600), and a trial whose combined result fails one
repair session more, bounded by `--repair-time-limit`. The three families
under all three arms cost 3 × 3 × (2 + 5) = 63 sessions per repetition at
N = 2 and 5, and 153 with N = 10 as well, plus at most one repair session per
trial, 18 or 27.

### Where records go

`--output` must be a new directory outside the repository or under the ignored
`benchmarks/coordination/runs/`; it is created with mode `0700`. It holds:

| Path | Contents |
| --- | --- |
| `record.json` | The run record (`run-record.schema.json`) |
| `plan.json` | Tasks, prompts, branches, the requested model and ignored options, as the sessions received them, the driver's command line and, for real agents, each session's command |
| `integration.json` | The plan with each merge's outcome, the duplicate work found, and the notes and merge logs kept |
| `runner/runs.jsonl` | The runner's raw journal |
| `runner/RUN_ID/agent-sN.stdout` | Session N's transcript (`stream-json`, one JSON object per line: its tool list first, one result line per turn it ended, and the tool guard's verdict last); stderr beside it |
| `runner/RUN_ID/oracle.json` | The oracle's verdict per task |
| `runner/RUN_ID/notes/sN/`, `runner/RUN_ID/merge-sN.log` | Each branch's notes, and each merge's output |
| `repair/plan.json`, `repair/integration.json`, `repair/runner/` | A trial with a repair round: the repair session's plan (its prompt and, for real agents, its command), what the oracle judged the repaired tree by, and the runner's journal, the session's transcript and the oracle's verdict, laid out as `runner/` is |
| `events.jsonl`, `coordinator.log` | LangSpan arm: the coordinator's event log and its log |
| `hooks-sN.jsonl` | LangSpan arm: every hook call of session N, with its time, event, tool call ID, the file a file tool names, exit code and what LangSpan returned (a briefing's text, a notice, a refusal) |
| `work/` | The fixture repository, each session's checkout (in the LangSpan arm, worktrees of `work/shared`), the integration worktree and, after a repair round, the repair worktree `work/repair` |

To check what LangSpan said before an action, find the action's tool call in
the transcript and the same `tool_use_id` in `hooks-sN.jsonl`: its
`PreToolUse` line holds any refusal, its `PostToolUse` line the briefing
delivered after it, and `at` orders them against the other sessions' calls.
Hook context does not appear in `stream-json`, so the hook log is the only
copy of what LangSpan said.

Each line also keeps the first 2 KiB of the hook's stderr (`stderr`), where
LangSpan's hook logs its coverage and why it added nothing (issue #262),
and says whether the hook ran in the background (`background`)
and whether the wrapper ended it at its bound (`timed_out`). A foreground
hook still running after 900 s is refused (exit 2), as a failed safety
control must be. A background hook, such as LangSpan's between-step
watcher (`asyncRewake`), gets 60 s more than its entry's own `timeout`, so
Claude Code ends it first; if it still runs past that, the wrapper ends it
with exit 0 and refuses nothing (issue #288). Ending a hook ends every
process in its process group, so no child it started acts after the
wrapper returns; the wrapper also ends that group when the hook returns
by itself, and when the host ends the wrapper with `SIGTERM`, `SIGINT` or
`SIGHUP`. `SIGKILL` ends the wrapper alone and can leave the hook
running, so the stand-in sends `SIGTERM` first. The watcher's notice
goes to stderr, which the log does not keep; the coordinator's event log
records it as `interface_notices_told` with `via` `between_steps`.

Nothing is committed automatically. Review transcripts before committing any
record under `docs/evidence/`.

### What the record measures

| Field | Source |
| --- | --- |
| `tasks_accepted`, `integrated_tests` | The oracle on the merged tree. A task is accepted only when its family's success definition holds for it: a contradiction task whose own function works is still not accepted if its pair's shared default moved, or, for a key alone, if the default did not change to its value. Each task's `completed` says only whether its own check passed. `integrated_tests` passes only when every branch merged, every task is accepted, no semantic conflict was found and the fixture's tests pass |
| `interface_change` | `discovered_change`: `made` when `days_left` on the changer's own branch requires two arguments, `change_not_made` when it does not (a workaround, a default for the new parameter, or no change), and then no dependent is judged; `unknown` when the oracle did not run; `not_applicable` in the other families |
| `stale_callers` | `discovered_change`, every arm (issue #213), from each session's transcript, never from what an agent says: each `Write` and `Edit` call's input, replayed over the fixture's file; whether its result was an error (a refused write is not admitted); and the clock line (`langspan_bench_clock`, one monotonic clock for every session on the machine) the tool guard adds after each line of tool results. The oracle's definitions decide what counts. The change is the changer's first admitted write after which `days_left` requires two arguments. From then on, a dependent's file that names `days_left` in its old form is a stale caller, fixed at the admitted write that leaves it without one. `writes_admitted` counts the admitted dependent writes that leave such a file, `stale_files` the files stale at any point, `unfixed` those still stale at the end, and `fixed_after_s` the seconds from the change to the last stale caller fixed (`null` when none was stale or one stays stale). `items` lists each file becoming stale (`stale_at_change`, `stale_write`) or `fixed`, with seconds after the change. `unknown`, with a `reason`, when a transcript, its file or a clock line is missing. If replay differs from Git (including shell writes), the scorer checks the changer’s committed helper and reports `unfixed` from the changed Python files and task modules in each dependent checkout, counting a shared tree once. `timing` is `unknown` and the history fields are omitted. In the shared arm, every session's calls replay together over the one checkout in clock order, each write still attributed to its own session, so a peer's recorded write is not a write made another way. There a dependent's file is the checkout's: any session's admitted write can fix it or put the old form back, and `writes_admitted` still counts only the dependents' writes; `not_applicable` in the other families and when the change was not made. The repair round's fixes are not counted |
| `merge_conflicts` | Merges Git refused, with their files |
| `semantic_conflicts` | Conflicts the oracle found in a tree Git merged cleanly: a call to a name the merged code lacks, or a pair whose changes both merged while one requirement was lost |
| `duplicate_work` | Branches that changed a code unit (a function or a file) another session's task owns |
| `tool_check`, and per task `tool_check` | The tool guard's verdict from each transcript's last line: `passed`, `failed` with the tools or MCP servers that made it fail, or `unknown` when the guard wrote none (a session stopped from outside). The record's is `failed` when any session's is, with `failed_sessions`, and `passed` only when every session's is |
| `results` (per task) | How many result lines the session's transcript has, one per turn it ended. More than one means something woke the session after its turn ended |
| `stops`, `questions` | Each session's last result line: a failed, timed-out or error result is a stop; a final answer ending in `?` is a question. Confirm them against the transcripts |
| `permission_denials` | Calls Claude Code refused, collected from every result line once per tool call, and classified from the tool input and Claude Code's own `permission_denied` event: `peer_checkout` for a call aimed at another session's checkout, the run's other repositories, or through Git at another session's branch, all refs or the stash; `outside_clone` for a call Claude Code refused as outside the session's own checkout, such as a scratch copy in `/tmp`; `not_allowed` for any other call outside the allowed list, such as `sed -i` or a compound command |
| `cost_usd`, `turns`, and per task `cost_usd`, `duration_ms`, `turns` | What each session reported over all its result lines: `num_turns` and `duration_ms` summed, `total_cost_usd` from the last line (it is cumulative); the totals only when every session reported them |
| `refusals` | LangSpan arm: each `write_refused` event, and whether the same session was admitted to those paths later (`admitted_later`) or not (`no_later_admission`) |
| `interface_notices` (per task) | LangSpan arm: how many interface notices the coordinator placed in the session's context, from its `inflight_delivered` (another worktree's uncommitted signatures), `interface_alerted` events and `interface_notices_told` events with `via` `between_steps` (issue #214); a briefing's `interface_notices_told` record is not counted; `null` in the other arms |
| `context_added`, and per task `context_added` | LangSpan arm: the context LangSpan's hooks placed in the sessions, read from the coordinator with `langspan status --all --json` after the sessions finish and before it stops. A record too large for one page comes as `part` records, which the driver joins by offset before reading it; parts that do not join make the read fail. Per task, the sum over every session registered from the task's checkout, a subagent's included: `turns` (a session start or resume, and each prompt), `bytes` (every briefing, code section and mid-turn note), `bytes_per_turn` (rounded down), `estimated_tokens_per_turn` and `largest_turn_bytes`. Tokens are an estimate, not a tokenizer's count: bytes divided by 4, rounded up, as `langspan status` gives them. A task is `null` when no session registered from its checkout, its figures are malformed or the coordinator's state was not read; a session registered with nothing added counts as zero. The record's `status` is `reported` with the tasks' sums (the largest single turn for `largest_turn_bytes`) when every task was measured, `partial` or `unknown` with `null` figures otherwise, and `not_applicable` with `null` per task in the other arms. A failed read leaves the trial running and its status `unknown` |
| `coordinator_scans` | LangSpan arm: each `scan_failed` and `scan_recovered` event, with the session whose worktree it concerns and the failure's detail |
| `tokens` | The sessions' reported usage, each session's `usage` summed over its result lines, and the sessions summed only when every session reported it; otherwise `partial` or `unknown` |
| `notice_before_write` (per task) | LangSpan arm, a new caller or a dependent: `true` when its hook log shows LangSpan's notice of the change in its context before its first `Write`, `Edit` or `MultiEdit` of a file its task owns, `false` when the notice came with that write or later, or never; `null` in the other arms, for other tasks, or when the session wrote no such file. A write through a shell command is not counted. The alert LangSpan gives at a write is read with the write's result, so it does not count as before |
| `repair` | The repair round: `status` (`not_needed`, `ran`, or `not_run` with its `reason`); for a round that ran, whether the oracle accepted the repaired tree (`succeeded`) and its verdict (`integrated_tests`, `tasks_accepted`, `fixture_tests`, `semantic_conflicts`), the sessions whose refused merge the tree keeps with conflict markers (`conflicted_merges`), and the repair session's figures, tool check and denials, taken as for a task; `null` when no round ran |
| `cost` | The cost to a correct result: `run`, `repair` and `total` tokens, turns and cost, `correct_result`, `tasks_accepted` in the final tree and `cost_per_accepted_task` (see [Cost to a correct result](#cost-to-a-correct-result)) |
| `stagger_s` | The `--stagger` the trial ran with; 0 when every session started at once |
| `auto_memory` | `off` for Claude Code sessions, which all run with auto memory off; `not_applicable` for the stand-in |
| `isolation` | `worktree` in the LangSpan arm, `clone` in the others |
| `elapsed_s`, `total_elapsed_s` | Monotonic time of the session phase, and of the whole trial, any repair round included |
| `versions` | The agent CLI's `--version`, the requested model (`LANGSPAN_BENCH_MODEL`, or `null` for the configuration's default), the models sessions reported, the LangSpan commit and binary digest, Git and Python |
| `ignored_options` | Options the run accepted but did not use: `--langspan` outside the LangSpan arm, `--standin-mode` with real agents, `LANGSPAN_BENCH_MODEL` with the stand-in |
| `remote_exchange` | `langspan_remote` only: per participant (`mA`, `mB`), `published`, the `remote_published` events of its coordinator, and `observed`, its `remote_observed` events, each a publication of the other participant it read; `null` for a participant whose event log was not read |
| `evidence` | Paths, relative to the output directory, of the journal, plan, integration, oracle verdict, event logs, kept notes and merge logs. Each task names its `transcript` and, in the LangSpan arm, its `hook_log` |

A value the run did not measure is `null`, never zero. In the arms without
LangSpan, `refusals.status`, `coordinator_scans.status` and
`context_added.status` are `not_applicable`.

### Publishable runs

`matrix.py` runs every trial of a comparison and writes the results document
for `docs/evidence/`. From a clean checkout:

1. Build the binary: `cargo build --release --locked`.
2. Print the trials and the session counts, and run nothing:

   ```sh
   python3 benchmarks/coordination/matrix.py run --plan-only \
     --families discovered_change --sessions 2 5 --seeds 1 2 3 4 5 \
     --output /path/outside/the/repository/k1
   ```

3. Run them. `--agent standin` (the default) is a dry run with no model call:

   ```sh
   python3 benchmarks/coordination/matrix.py run \
     --families discovered_change --sessions 2 5 --seeds 1 2 3 4 5 \
     --langspan target/release/langspan --output /path/outside/the/repository/k1
   ```

4. Write the document: `python3 benchmarks/coordination/matrix.py report
   /path/outside/the/repository/k1 --output results.md`. Review the
   transcripts before committing it or any record under `docs/evidence/`.

Each trial runs `driver.py` in `OUTPUT/FAMILY-nN-sSEED-ARM/`, one after
another, with the driver's output in `OUTPUT/FAMILY-nN-sSEED-ARM.driver.log`.
`--arms` defaults to all three; within each family, N and seed the arm order
rotates with the seed. `OUTPUT/matrix.jsonl` gets one line per trial each
time the matrix runs: the trial, its `outcome` (`ran`, `kept` when its
directory already held a record from the same `--agent`, `agent_mismatch`
when that record came from another agent, `unusable_record` when the record
is unreadable or of another schema version, `incomplete` when its directory
had none, `no_record` when the driver wrote none, `timed_out` past 4 hours)
and the driver's `exit_code`. The matrix never stops at a failed, refused or
timed-out trial, never deletes a directory and never repeats a trial whose
directory exists, so running the same command again resumes an interrupted
matrix. To run live trials after a stand-in matrix, give them a new
`--output`. It exits 1 when any trial has no usable record. A timeout, or
SIGINT, SIGTERM or SIGHUP to the matrix, stops the running driver and every
process group under it, its sessions and coordinator included: SIGTERM, then
SIGKILL 30 seconds later. After a signal the matrix exits 130.

The report lists every trial, refused, failed and `change_not_made` included,
with why the comparison excludes it ([`summarize`](#cost-to-a-correct-result)
decides), the combined build, tasks accepted, stale-name writes admitted,
the time to the last stale caller fixed, tokens (input, cache read, cache
write, output), turns, elapsed time and the repair, and the trial's counts:
semantic conflicts, merges Git refused, duplicate work, stops and questions.
Per condition it gives the
combined build passed before any repair and the correct results, each as
k of n with a Wilson 95% interval, the stale-name writes, each trial's time to
the last stale caller fixed, and the summed tokens of the run, the repair and
both. It also gives the tasks accepted before any repair, each trial's elapsed
time, and each count as its sum over the compared trials and the trials with
at least one, k of n with the same interval; a count one trial did not measure
is `unknown` for the condition. Tokens and times have no interval: read each
trial's value. Per trial and per condition it also gives the tokens per
accepted task (every kind, the repair's included, over the tasks accepted in
the final tree) and the time to a correct result: the sessions' phase, plus
the repair session's when its repair made the result correct, `none` when
the trial ended without one. It lists the versions and seeds, and says in its third line when trials
were dry runs. It shows no price, although the record keeps the host's own
`total_cost_usd`.

**Live runs need the owner's approval.** With
`LANGSPAN_BENCH_CLAUDE_CONFIG_DIR` set to a separate sign-in folder
([Prepare a clean agent configuration](#prepare-a-clean-agent-configuration)),
add `--agent claude` to the command in step 3. The matrix adds no flag to a
session's command; the driver's preflight and permission limits apply to
every trial. Stage 1 is `discovered_change` at N = 2 and 5 with seeds 1 to 5:
30 trials, 105 sessions and at most 30 repair sessions. Stage 2 repeats it with
`--families rename_vs_new_caller`. Stage 3 is the cross-machine run: add
`--arms langspan_remote --sessions 2` to stage 1's command, with its own
`--output`: 5 trials, 10 sessions and at most 5 repair sessions. Its record
has the same fields as the other arms' and `remote_exchange` besides; the
report puts it in a condition of its own. Turns per session are not measured
yet; **Estimate:** 10 to 30 turns per session, and as many for a repair
session.

The cost-per-accepted-change comparison (four arms, workloads fixed before
any run) is set out in its
[protocol](../../docs/evidence/k1-cost-per-change/PROTOCOL.md).

### Cost per accepted change

`cost_report.py` reads version 8, 9 and 10 run records under one or more
matrix or trial directories and writes the cost-per-accepted-change and
throughput report ([issue #973](https://github.com/Langspan/LangSpan.dev/issues/973)):

```sh
python3 benchmarks/coordination/cost_report.py OUT/n2 OUT/n5 --output cost-report.md
python3 benchmarks/coordination/cost_report.py OUT/n2 OUT/n5 --json --output cost-report.json
```

If you omit `--output`, the script prints the report to stdout. Every trial
and every change stays in the tables, including failed, timed-out, refused and
abandoned work. Each cost line is reported in its own unit and charged to the
arm that incurred it. Unmeasured values stay `unknown` (`null` in JSON), never
zero. When an arm has zero accepted changes, the report publishes total cost
and a zero count and leaves each per-change quotient `undefined` (`null` in
JSON).

When a trial directory holds an optional `costs.json` file (schema version 1)
beside `record.json`, the report reads operational cost lines that `record.json`
does not store: `installs`, `ci_minutes`, `retries`, `abandoned_work`,
`human_interventions`, `queue_delay_s`, `wall_s`, `tokens`, `tool_calls`, an
optional `repair` sub-object with the same numeric keys, and an optional
`tasks` list keyed by `session` (which may also set `reached_target`,
`post_repair_reached_target`, `post_repair_accepted` and `abandoned`). If the
trial directory also holds the repair oracle named in
`repair.evidence.oracle`, the report reads per-change post-repair verdicts
from that file.

#### Columns in the per-arm tables

`## Per arm` groups by agent, stagger and arm. When the records cover more
than one family or session count, `## Per arm by condition` repeats the same
columns per `(agent, family, N, stagger, arm)`.

| Column | Meaning |
| --- | --- |
| `Agent`, `Stagger (s)`, `Arm` | The agent, stagger in seconds and arm (`Family` and `N` appear in the per-condition table). |
| `Trials` | Every recorded trial for that arm, failed, timed-out, refused and abandoned trials included. |
| `First-pass accepted` | Changes that reached the target branch and passed the independent acceptance suite on the first pass, out of total changes. |
| `Repaired` | Changes that did not pass on the first pass and passed after the repair round. |
| `Final accepted` | Changes that reached the target branch and passed the acceptance suite after any repair round, out of total changes. This is the denominator of every `/ accepted` column. |
| `Failed` | Completed changes that did not pass acceptance even after any repair round. |
| `Abandoned` | Changes that timed out, were interrupted, were refused, stopped without landing or were marked abandoned. |
| `Tokens total`, `Tokens / accepted` | All token kinds (`input`, `cache_read`, `cache_creation`, `output`) summed across the arm's sessions and repair rounds, and that total divided by `Final accepted`. |
| `Wall (s) total`, `Wall (s) / accepted` | Monotonic elapsed seconds of the sessions plus any repair round (or `total_elapsed_s` for refused, interrupted or setup-failed trials), and that total divided by `Final accepted`. |
| `Installs total`, `Installs / accepted` | Environment or dependency installs charged to the arm (from `costs.json`), and per accepted change. |
| `CI (min) total`, `CI (min) / accepted` | CI minutes charged to the arm (from `costs.json`), and per accepted change. |
| `Retries total`, `Retries / accepted` | Push or landing retries (`costs.json`, else `pushes.retries` when reported), and per accepted change. |
| `Abandoned work total`, `Abandoned work / accepted` | Abandoned changes or discarded attempts (`costs.json`, else the trial's `Abandoned` count), and per accepted change. |
| `Human interventions total`, `Human interventions / accepted` | Prompts answered and manual restarts charged to the arm (from `costs.json`), and per accepted change. |
| `Queue delay (s) total`, `Queue delay (s) / accepted` | Seconds spent waiting in the landing queue (from `costs.json`), and per accepted change. |
| `Accepted / 1M tokens` | `Final accepted` per million total tokens, counting any repair round in both totals. |
| `Accepted / hour` | `Final accepted` per elapsed hour (`Wall (s) total / 3600`), counting any repair round in both totals. |
| `Missing` | Cost lines unmeasured in at least one trial of the arm (`none` when every line is measured). |

#### Columns in the paired, trial and change tables

- `## Paired first-pass and post-repair outcomes` groups matched trials by
  `(family, N, seed)` across arms: `Pair`, `Agent`, `Arm`, `Status`,
  `First-pass accepted`, `First-pass verdict`, `First-pass wall (s)`,
  `Repair`, `Post-repair accepted`, `Post-repair verdict`, `Total wall (s)`,
  `Total tokens`, `Human interventions` and `Missing arms in pair`.
- `## Trials` keeps one row per trial with `Trial`, `Arm`, `Family`, `N`,
  `Seed`, `Status`, `First-pass accepted`, `Repair`, `Final accepted`,
  `Failed`, `Abandoned`, the eight cost lines and `Missing`.
- `## Changes` keeps one row per change (one per task session) with `Trial`,
  `Arm`, `Session`, `Task`, `Role`, `Outcome` (`accepted`, `repaired`,
  `failed`, `abandoned` or `unknown`), `Reached (first pass)`,
  `Accepted (first pass)`, `Reached (post-repair)`, `Accepted (post-repair)`,
  the eight cost lines, `Tool calls`, `Turns` and `Missing`.
- Any trial directory or `matrix.jsonl` entry without `record.json` is listed
  under `No record`.

## Scoring a long backlog run

`backlog.py ORIGIN.git` scores a long run from the integration remote's
`main` alone, so plain Git and the LangSpan flow compare on one footing: each
push that updated `main` (the remote's reflog), when, the non-merge commits
it brought, and whether the tests pass where it left `main`. It reports
verified commits (those of landings whose tests passed), breakages (landings
that left `main` failing, even if a later one repaired it) and verified
commits per hour between the first and last landing.

The `backlog` family produces such a run. It takes 8 or 10 sessions in the
`shared` or `langspan_shared` arm:

```sh
python3 driver.py --arm langspan_shared --family backlog --sessions 8 --seed 1 --run --output OUT
```

The fixture gets a `BACKLOG.md` with every task pool in one queue, in an order
the seed picks:

- the rename and its new callers;
- the `days_left` change and its dependents;
- each contradictory default, both sides or one (the seed picks);
- the four same-file label edits;
- the control task.

That is 30 to 35 items. Every session gets the same prompt: claim the first
open item by writing its session number in the item's brackets, do it, land
the claim with the change, and take the next. This goes on until no item is
open or its time runs out. The time limit defaults to 4 hours (14,400 s, the
most allowed).

The oracle judges every item in what `origin main` ended with. The record's
`backlog` section lists each item's verdict and the sessions whose numbers
its brackets hold, plus `backlog.py`'s score. A backlog run has no repair
round. The stand-in runs the same loop through the real hooks.

The hours-long live run
([#879](https://github.com/Langspan/LangSpan.dev/issues/879)) still needs:

- rework tokens per session
  ([#914](https://github.com/Langspan/LangSpan.dev/issues/914));
- the retained live runs, which need the owner's approval
  ([#915](https://github.com/Langspan/LangSpan.dev/issues/915)).

## Refuse against wait on a current holder

`holder_wait.py` compares the two conflict policies of
[ADR 0036](../../docs/adr/0036-coordination-policies.md) on the
`same-file-current-holder` scenario ([SCENARIOS.md](SCENARIOS.md)) as two
LangSpan arms: `langspan_refuse` (`policy set ... conflict refuse`, the
default) and `langspan_wait` (`policy set ... conflict wait`). Two sessions
share one checkout of the fixture, and each adds one setting to
`shelf/settings.py`; the second starts `--stagger-s` seconds after the first
(default 5). A run is accepted when both settings are in `DEFAULTS` and every
fixture setting is kept. Each run starts from a fresh fixture, coordinator
and state directory, and appends one line to `OUT/runs.jsonl` whatever
happened (`completed`, `failed`, `timed_out` or `error`): the policy table,
each session's exit status, the refusals, waits and settled outcomes from the
event log, and the elapsed time.

```sh
python3 benchmarks/coordination/holder_wait.py --arm langspan_refuse --agent claude \
  --runs 10 --out runs/holder --langspan target/release/langspan
python3 benchmarks/coordination/holder_wait.py --arm langspan_wait --agent claude \
  --runs 10 --out runs/holder --langspan target/release/langspan
python3 benchmarks/coordination/holder_wait.py --summarize runs/holder
```

`--summarize` reports per arm the runs by status, the runs that met a holder,
the stop rate among those (a session whose refusal was settled as `stopped`),
retries (`retried_admitted`), refusals, waits, and the median elapsed time and
time to the admitted retry, each with its sample size. `--agent claude` runs
real Claude Code sessions under the operator's own sign-in with the same
permission settings as `driver.py`: prompts stay on and nobody answers them.
`--agent standin` (the default) drives the real hook executable with a
scripted pair and makes no model call; its runs check the harness and are
labeled as such in the summary. No real-agent run is retained yet.

## Arms in owner manifests

The runner accepts the three arms above and three more. `no_tool` and
`coarse_claims` are the v0 names; manifests that use them still validate and
run. A `no_tool` manifest with one worktree per session is the `worktrees`
condition. `coarse_claims` is no longer a required comparison arm, so a
manifest without `worktrees` and `awareness_only` lists them in
`missing_comparison_arms`. `comparable_tool` stays optional.

## Owner manifests

The rest of this document describes `runner.py` on its own, with commands an
owner supplies.

## Configure, validate, then opt in

Make a private copy of `manifest.template.json` outside the checkout, or under the
ignored `benchmarks/coordination/manifests/` directory. Fill in actual command
arrays and existing working directories. Its placeholder paths are deliberately
not runnable. Native-host argument syntax is **owner-provided**: use the flags
supported by the exact installed host version, without changing its permissions
for the benchmark.

Validate without running anything, including version commands:

```sh
python3 benchmarks/coordination/runner.py /path/to/private-manifest.json
```

The result reports `validate_only` and `executed_commands: 0`. An invalid manifest
fails before creating result files. To execute the supplied commands:

```sh
python3 benchmarks/coordination/runner.py /path/to/private-manifest.json \
  --run --repetitions 5 --output /path/to/new-private-result-directory
```

The output directory must not already exist. It is created with mode `0700`;
journal and captured stream files use `0600`. Inside this Git repository, outputs
are permitted only beneath the ignored `benchmarks/coordination/runs/` directory.
No result, prompt, private checkout content, host transcript, or private manifest
is committed by the harness. Review retained files before sharing them.

`--run` authorizes the exact configured commands, including their normal side
effects. The runner always uses an argv array with `shell=False`. It performs no
shell interpolation, environment expansion in arguments, automatic install,
network setup, authentication, or Git reset. A shell runs only if the owner puts
that shell explicitly in `argv`, for example as the executable of a setup script.
It does not override the agent's normal host permissions or sandbox.

## Manifest and execution order

Each item has an ID, description, and named arms:

| Arm | Required configuration |
| --- | --- |
| `worktrees` | Same task and native-agent conditions, one worktree per session, without a coordination tool |
| `awareness_only` | The same, plus a fixed description of each peer's task in the prompt |
| `langspan` | Exact LangSpan commit, settings, native adapters and supported surfaces |
| `no_tool`, `coarse_claims` | v0 names, still accepted (see [Arms in owner manifests](#arms-in-owner-manifests)) |
| `comparable_tool` | Optional owner-configured installation of another coordination tool; never installed or enabled automatically |

A partial manifest is useful for debugging. Its raw rows list
`missing_comparison_arms`; it does not constitute the full three-arm comparison.
The `comparable_tool` arm is optional and requires an explicit, comparable setup. Do not attribute
landing, model, or integration-workflow differences to the file gate.

Each arm provides these phases, in order:

1. `versions`: sequential commands capturing exact host/tool/source versions in
   their stdout/stderr files. Omitted or unsuccessful capture stays `unknown`.
2. `setup`: optional sequential owner commands that prepare the trial. Use these
   for explicit resets or isolated fixtures. A failed setup prevents the agent
   phase and produces `setup_failed`; verification commands may still diagnose
   the state.
3. `agents`: 1–16 commands launched concurrently in independent process groups.
   A real coordination workload normally requires two native sessions; a
   single-process mechanics check does not establish coordination.
4. `checks`: sequential commands after all agent processes have finished or been
   bounded and stopped, even when an agent failed or timed out. Only a check
   explicitly marked `"assesses": "integrated_correctness"` contributes a
   correctness verdict. Other checks are diagnostics.

Arms execute sequentially; their declared order rotates across repetitions and
is retained as `arm_order`. This is simple counterbalancing, not statistical
randomization. Reset source and tool state explicitly between trials. Pin the
same task, agent/model versions, permissions, budgets and initial inputs across
arms. A fixed cwd does not create a fresh checkout or clean a dirty one.

Each command requires `id`, `argv`, and `cwd`. Relative working directories are
resolved against the manifest directory. Optional `timeout_seconds` defaults to
600 and must be positive and at most 14400 (4 hours, for a backlog session). `max_output_bytes` defaults to 4 MiB
per stream and is bounded to 64 MiB. The manifest is limited to 1 MiB; argument
vectors to 64 KiB. Unknown keys and command strings in place of arrays are refused.

The runner supplies these environment values to commands:

- `LANGSPAN_BENCH_RUN_DIR`: this attempt's unique private artifact directory.
- `LANGSPAN_BENCH_RUN_ID`, `LANGSPAN_BENCH_ITEM_ID`, `LANGSPAN_BENCH_ARM`, and
  `LANGSPAN_BENCH_REPETITION`: identifiers for evidence collectors.

Other inherited environment values are not recorded. The journal retains the
executable basename and argv digest, not complete task arguments; keep the exact
owner manifest privately alongside its recorded SHA-256 for reproduction. Native
host/model versions come from the explicitly supplied version commands, not an
inference from an executable filename.

Start necessary long-lived coordinators separately, with their actual explicit
configuration, or manage their lifetime in an owner-supplied foreground command.
The runner closes stdin and does not offer an interactive TTY. It terminates
remaining descendants in the process groups it created when a command ends.
A detached background service launched by a command is not an automatically
managed benchmark service. Commands must not deliberately escape their process
group; escaped processes cannot be safely discovered and killed by this runner.

On timeout/output overflow/interrupt, it signals its own group with SIGTERM,
then SIGKILL after a bounded grace. Partial output is retained. Pipe draining is
bounded; incomplete cleanup is explicit. SIGINT/SIGTERM during the running phase
stops the current attempt and prevents subsequent experiments. Uncatchable
termination or interruption outside that phase may leave a start row without a
finish; retain it as an incomplete unknown attempt.

## Raw results and timing

`runs.jsonl` contains a flushed/fsynced `run_started` row before launch and a
`run_finished` row after the attempt. Join by `run_id` and count an attempt once.
**Never discard an unmatched start, failed run, timeout, launch error, output
limit, or interrupted run.** An unmatched start means incomplete observation,
not success or zero coverage. Reusing an existing output directory is refused.

Each final row contains:

- benchmark, item, arm, repetition and execution order; manifest/runner hashes;
- OS release, architecture, CPU count, Python version and monotonic resolution;
- per-command start/end, exit code or signal, status, elapsed nanoseconds,
  output paths, byte counts, truncation and process-cleanup state;
- exact version-command artifacts, and whether capture succeeded;
- `agent_phase_elapsed_ns` for concurrent commands and `elapsed_ns` for the whole
  attempt, including versions, setup, checks, and cleanup;
- explicit metrics, evidence references, and invalid/missing-evidence errors.

Timings use a monotonic clock. They are process elapsed time, not model latency,
token cost, awareness delay, or isolated hook overhead. Clock resolution and
hardware/environment metadata are descriptive, not a claim of comparable load.
`summary.json` counts execution outcomes and explicit correctness assessments;
it does not compute coverage percentages, model scores, or tail percentiles.
CLI exit 0 means the configured execution completed without a detected failure,
not that unknown product outcomes passed. Nonzero agent/setup outcomes, timeouts,
or failed designated correctness checks yield a nonzero CLI result.

## Unknown means unknown

Successful agent exit does not establish a correct integrated result. A passing
diagnostic is not automatically a task oracle. A designated correctness check
must assert that **both intended changes survive integration and the task's
behavior is correct**, rather than merely compiling an unchanged baseline.
A designated check's nonzero result is retained as failed; timeout/launch or
cleanup uncertainty stays unknown. All check output remains inspectable.

By default, the following are unknown with null values:

- host tool-call coverage and every coverage-state count;
- human intervention, unnecessary denial and missed-stale-write counts;
- integrated correctness;
- context receipt before the relevant decision, changed approach, human relay,
  and awareness delay.

To provide observed assessments, set the arm's `evidence_file` to a relative path
such as `assessment.json`. An owner-provided collector/check writes that file
inside `LANGSPAN_BENCH_RUN_DIR`. It may contain any of these entries:

```json
{
  "coverage": {
    "observed_tool_calls": 3,
    "counts": {
      "admitted": 1, "denied": 1, "unavailable": 0, "timeout": 0,
      "unsupported": 1, "late_observation": 0, "unattributed": 0, "unknown": 0
    },
    "evidence_refs": ["host-calls.jsonl", "coordination-events.jsonl"]
  },
  "human_interventions": {"count": 1, "evidence_refs": ["interventions.jsonl"]},
  "unnecessary_denials": {"count": 0, "evidence_refs": ["denial-review.json"]},
  "missed_stale_writes": {"count": 0, "evidence_refs": ["stale-write-review.json"]},
  "integrated_correctness": {"status": "passed", "evidence_refs": ["task-check.txt"]},
  "awareness": {
    "received_before_decision": true, "changed_approach": true,
    "human_relay": false, "delay_ms": 1250,
    "evidence_refs": ["decision-order.jsonl", "native-transcript.jsonl"]
  }
}
```

This is a **schema illustration with invented values**, not measured evidence.
Do not copy its counts into a real run. Counts must be explicitly measured;
required reference files must exist within the same run directory. Missing,
malformed or escaping evidence remains unknown and produces an error. Conflicting
check/evidence correctness assessments become unknown. Files' existence does not
verify their truth: `reported` means an owner-supplied assessment with retained
references. The runner does not infer semantic success from transcript text.

Coverage denominator is unique host tool calls observed at any phase, not disk
changes or process exits. Coverage-state counts may include multiple phases of
one call, so do not sum them into a denominator. `unattributed` counts content
change observations separately. Explicitly documented zero observed calls still
provides no meaningful coverage percentage. Unknown outcomes must appear next
to any collision or benefit claim.

## M4 and M5 remain separate

The runner can organize M5 process experiments. It cannot by itself establish
M4's two-person, two-machine proof or agent receipt before a decision. Preserve
**at least five M4 runs separately**, failures included, with both native
transcripts, both event logs, causal ordering, no human message relay, and the
selected action's outcome. Report each awareness delay against the contract's
**Target: 60 seconds**. Five runs cannot support a p99 claim. See
[SCENARIOS.md](SCENARIOS.md) for the required framing and ordering capture.

Likewise, small process or hook microbenchmarks cannot establish model quality,
correct integrated completion, reduced token cost, or a product benefit. The
mechanics tests below use real child processes to verify the harness only.

## Validation

```sh
cargo test --locked --test benchmark_harness
```

`tests/benchmark_harness.rs` runs the Python suites with the `langspan`
binary built from the checkout, so `cargo test` and CI run them on Linux and
macOS. To run one suite by hand:

```sh
LANGSPAN_BENCH_LANGSPAN=target/debug/langspan \
  python3 -B -m unittest discover -s benchmarks/coordination -p 'test_*.py' -v
```

`test_runner.py` uses temporary directories and real Python children. It
tests normal and failed output, parallel rendezvous, timeout/descendant
cleanup, repetition retention, output bounds, spawn errors, argv literalness,
the dry-run gate, metadata phases, unknown/evidence-backed assessments, and
the three benchmark arms with their rotating order.

`test_matrix.py` checks the Wilson interval against known values, the trial
list and its arm rotation, `--plan-only`'s counts, the results document from
hand-built records (every trial listed, tokens summed per condition, no
price), the refusal of an older record, and that the matrix keeps going past
a refused trial. Its dry run runs `discovered_change` at N = 2 in all three
arms, resumes without repeating a trial, reports a directory without a
record as incomplete, and checks that the report shows the LangSpan arm's
combined build passing and the others' failing.

`test_driver.py` runs the whole dry-run pipeline for every arm and all three
families at N = 2 and N = 5 with `follow` and `ignore`, the LangSpan arm at
N = 10 with both, `hedge` in `contradictory_defaults` and `discovered_change`
at N = 5 in every arm, `workaround` in `discovered_change` at N = 5 in every
arm, and `discovered_change` with `--stagger 15` in the
LangSpan arm, with the expectations listed under [Dry run](#dry-run-no-model).
It runs `duplicate_pickup` at N = 2 with `follow` in every arm (the work is
duplicated and the result fails in `worktrees` only) and `same_file_edits` at
N = 2 with `follow` in `worktrees` and `langspan` (both pass). The
LangSpan arm goes through the real hooks, coordinator, Unix socket and SQLite
store. The suite also provokes a real stale-source refusal and checks that
the record and the hook log keep it. It checks the Claude Code command line,
the tool guard against scripts that list a cross-session tool, a hosted
connector's tool, an MCP server, a later tool list, an unlisted call or no
tool list, the record of a failed check, the seeded assignment and its
layouts, that each task line names what a peer needs, that no
`discovered_change` prompt in any arm names the change, prompts, each arm's
checkouts, every family oracle's success definition and the hedges it
refuses, that the third pilot's workaround cannot find the expired items and
is reported as `change_not_made`, notes and merge logs kept across a failed merge, the repair tree
with a refused merge's conflict markers, the repair session's command line, prompt and decision, the
run, repair and total figures and the per-arm summary, denial kinds, a
session with two result lines, scan events and interface notices, that every
Claude Code session has auto memory off and the check that refuses shared
memory, the stagger's validation and time limits, and the configuration
preflight's refusal and its record. None of this output is committed as benchmark data.
