# Checks and landing

**For:** developers who want a recorded check of an exact tree before
branches or commits reach the team's integration branch.
**Covers:** `check run`, `integrate check` and `land`; landing
your own commits under the repository's gate; and
how an agent's push to the default branch is routed.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)) and a registered
workspace.

## Check a tree

The CLI implements `check run`, `integrate check`, and `land`.

| Command | What it does |
| --- | --- |
| `check run` | Records its command and result with a Git-tree ID, including tracked files and untracked files that Git does not ignore. Different before-and-after trees or an unfinished command produce an inconclusive result. |
| `integrate check` | Combines branches in the order given and runs the command in a temporary checkout. |
| `land` | Recombines them and requires a passing check of the chosen name for the resulting tree; without one it exits 6. It pushes only with `--apply`, using a normal non-forced push and the repository's pre-push hooks. |

Check commands run with your environment; environment identity and ignored
files are outside the record. A check's recorded command line is redacted like
its output: a `--token` value or a key-shaped argument is stored and shown as
`[redacted]`, while the check's name and program stay readable. Prefer passing
secrets through the environment, which is never recorded.

## Land with --apply

```mermaid
flowchart LR
    Land["land --apply"] -->|"takes or waits for"| Turn["Push turn for<br/>workspace and target"]
    Turn -->|"has it"| Fetch["Fetch target, combine"]
    Fetch -->|"passing check for the tree"| Push["Non-forced push"]
    Push -->|"target moved"| Fetch
    Push -->|"accepted"| Landed["Landed and recorded"]
    Turn -->|"no turn"| Exit7["exit 7, nothing fetched"]
```

*Figure 1. `land --apply` takes the push turn first, then fetches and combines
onto whatever the landings before it pushed, and pushes only a tree with a
passing check.*

With `--apply`, `land` first takes the push turn for the workspace and target.
If another landing has it, it waits in line for it, first come first served.
Only once it has the turn does it fetch the target, so it combines onto
whatever the landings before it pushed and, with `--check-again`, checks that
new tree.

| Option or rule | Detail |
| --- | --- |
| `--wait-s` | How long to wait for the turn: default 240, at most 3600; `--wait-s 0` returns at once, as before. |
| Line length | At most 8 landings wait per target. |
| A waiting landing that is killed | Leaves the line once it has not asked for 15 s. A daemon restart empties every line. |
| `--check-again -- COMMAND...` | Runs the check inside the turn to get one for the new tree. |
| `--json` | Prints the whole result, including every attempt. |

`langspan land-queue WORKSPACE --onto BRANCH` shows who holds the turn and who
waits (also in `langspan status`). `langspan land-cancel WORKSPACE
--onto BRANCH --request-id ID` stops a waiting landing.

If the push is refused because the target moved, it combines again and
retries, at most three attempts, and lands a new tree only with a passing check
for it. A refusal by a hook or a protection rule is not retried.
When Git reports the push as stale and the target does not hold the
candidate, a submission clears its saved push candidate, so a later run lands
again instead of ending `push_unknown`. A failed push whose candidate is on the
target anyway is recorded as landed, once.

| Exit | Meaning |
| --- | --- |
| 2 | The push did not finish and the remote branch is still at the earlier tip: nothing was pushed. |
| 6 | No passing check of the chosen name for the resulting tree. |
| 7 | No turn: it did not wait, the line was full, its wait ran out, or it was canceled. It prints the holder and the line, having fetched and pushed nothing. |
| 8 | The push went through but recording the landing failed; it names the pushed commit. |
| 9 | The push did not finish and the remote branch is elsewhere: whether it happened is not known. |

When the push did not finish, LangSpan asks the remote where the branch is: at
the pushed commit it is landed and recorded. Exit codes 8 and 9 print the `git
ls-remote` command that shows the remote branch.

## When branches do not combine

When branches do not combine, `integrate check` and `land` name the
conflicting paths. For the first 8 files, they show up to 4 conflicting hunks
each:

| Shown per hunk | Bound |
| --- | --- |
| The target's side and the branch's side | Each with its first line number in that version and its line count. |
| Lines | The first 6, at most 200 characters each, control characters replaced. |
| Git's conflict type | Per file, such as `contents` or `modify/delete`. |

These lines are the repository's text, shown as data.

## Inconclusive integration checks

An inconclusive `integrate check` says why, in the same words on the CLI and
in the `--json` result's `inconclusive` field:

| Field | Holds |
| --- | --- |
| `cause` | `changed_during_run`, `checked_out_differently`, `did_not_finish`, or `replayed` for a retry of a request whose record does not keep the reason. |
| `message` | What happened. |
| `changed` | Up to 20 changed files, with whether each was added, modified or deleted and whether it is untracked. |
| `changed_total` | The count of them all. |
| `next` | What to do. |

A check command that writes a file the branch does not track, such as a lock
file a build tool creates, is the usual cause. Commit the file on the branch or
add it to `.gitignore`, then run the check again under a new request ID. The
paths are the repository's text, redacted and without control characters.

## Compare definitions across branches

`integrate check --symbols`
also compares the branches' definitions before the command runs. For each
branch, the files it changed in an indexed language (up to 1000, each up to
1 MiB) are read from Git's object database at the branch and where it started
from the target, and indexed in memory. `graph.sqlite3`, the checkout and the
refs are not written.

The record's `symbol_findings` holds at most 32 findings, each a name match
between two branches:

| Finding | Meaning |
| --- | --- |
| `both_changed` | Both branches changed one definition's signature, in the same file, to different signatures. |
| `changed_and_called` | One branch changed a signature, and another added a call whose argument count fits the old signature but not the new one (the rule of the write-time break alert, ADR 0029). `args` is the call's count and `takes` the new signature's. |
| `removed_and_used` | One branch removed or renamed (`renamed_to`) an exported definition, and another added a line that mentions its name. |

```text
$ langspan integrate check app --onto main --name unit --symbols feat/sync feat/import -- cargo test
...
unit passed on the combined tree 7ac1...
Definition findings (found by name; advisory):
- changed_and_called: "save" now takes 2 arguments (feat/sync, "src/store.rs":40); feat/import calls it with 1 at "src/import.rs":18
```

A branch that itself changes or adds a definition of that name is not told
about it. Each finding gives the branch, path and line on both sides; `more`
counts the findings past 32, and `files_indexed` and `files_skipped` say what
was read.

Findings are advisory: they never change the check's result, its exit code or
what `land` requires. If indexing takes more than 10 seconds or Git fails,
`note` says the findings were skipped, and the check runs as without
`--symbols`. A retry of the same request returns the recorded findings.

## Renames while a branch was open

Combining always follows renames, whatever `merge.renames` is set to. When the
target renamed a file after a branch started, the branch's edits to the old
name are combined into the new file, and the result's `renames` (and the
printed output) says which. Inexact renames are looked for among at most 1000
files on each side; exact renames are always found. By default combining is a
merge: the branches' commits are pushed as they are (see ADR 0007).

When the target renamed a function in the same file after a branch started
(same body, new name), and the branch's added lines still mention the old name,
`integrate check` and `land` list it in `identifier_renames`:

| Field | Holds |
| --- | --- |
| `from`, `to` | The old and new names. |
| `path` | The defining file. |
| Uses | Each a path and line in the branch's own version; at most 16 renames and 32 uses each. |
| `identifier_renames_incomplete` | When they could not all be looked for, for example because a changed source file does not parse. |

Names are matched as whole words, not resolved.

### Adapt renames or rebase

```sh
langspan land app --onto main --name tests my-branch --apply --adapt-renames --check-again -- cargo test
langspan land app --onto main --name tests my-branch --apply --rebase --check-again -- cargo test
```

| Option | Effect | When it refuses |
| --- | --- | --- |
| `--adapt-renames` | Adds one commit on top of your branch, without checking it out, that replaces each listed use of the old name with the new one, and lands that tree only on its own passing check. The result's `adapted` names the commit; your branch is not changed, so fetch that commit to keep it. | When the rewrite is not certain (your branch already mentions the new name, changed the old definition, or the target still defines the old name elsewhere), nothing is rewritten or pushed: the result is `not_adapted`, exit code 2, with the reason, and each rename's `uncertain` says why. |
| `--rebase` | Replays your branch's commits onto the target instead of merging, for linear history. The new commits keep their author, date and message, only the final tree is checked, and `rebased` lists each original and new commit. | A commit whose replay conflicts stops the landing as `not_combinable` with that `commit` and its hunks. A branch with merge commits, even one that would fast-forward, or a landing with more than 64 commits to replay across all its branches, is `not_rebased`. |

Landing the same branch again afterwards finds its changes on the target and
reports nothing to land. Neither flag ever forces a push or changes your
checkout.

Both also work on `integrate check`, so a check recorded with the same flags is
the evidence a later `land` with them uses. Through MCP,
`langspan_land` takes `rebase` and `adapt_renames`.

## Land your own commits under the repository's gate

To put the commits `langspan commit --mine` printed on the team's integration
branch, run `langspan land COMMIT...` from the checkout, oldest first, without
`--onto`. Only the named commits land, each applied on its own. When a named
commit builds on an unlanded commit you didn't name, its changes would stay
out and the gate would test the result without them, so `land` refuses
before the gate, whoever made that commit, and prints the command that names
both. The refusal names the session that made each commit, from this
checkout's reflog of `commit --mine` and `commit --shared`.
`--alone` lands only the named commits on purpose.

A lead whose workers hand it their commits with `commit --mine --handoff
LEAD` lands them all with `langspan land --ready`: every handed-off commit
the integration branch, as last fetched, has no copy of and no landing
already waits to land, oldest first, in one batch (see
[Landings in batches](#landings-in-batches)). Each producing session's
commits are one landing, so a failing gate is bisected between workers,
and each landing prints its own result; `--json` gives `ready` and one
`landings` entry each. Commits named with `--ready` join the batch as the
lead's own landing. While any handed-off commit is ready, `land` without
`--ready` is refused before the gate: the refusal names each
ready commit by short ID and producing session and gives the `--ready`
command, and with `--json` lists them under `ready`. `--alone` lands only
the named commits, or the session's own, anyway. Handoffs are read from the
coordinator's event log; one older than the log keeps, or
withdrawn, is not counted, and you land it by name. The handoff's text is
the sender's claim, not authentication: a ready commit lands only through
the gate. The repository declares the branch and the gate once, in a
committed `.langspan/land.json`:

```json
{"version": 1, "onto": "main", "gate": ["sh", "scripts/land-gate.sh", "tier1"],
 "policy": ["tools/gate-checks", "rust-toolchain.toml", ".config"], "timeout_s": 60}
```

> **Test the current directory, never the script's own.** The gate runs in a
> clean checkout of exactly the commit being landed, and that is its current
> directory. The script itself comes from a separate checkout of the branch it
> lands onto, so a commit can't change its own gate, and `$0` points there.
> That policy checkout holds only `.langspan/`, the gate script's own
> directory (the script alone when it sits at the top), and the paths
> `land.json` lists under `policy`. A script that starts with
> `cd "$(dirname "$0")/.."`, or finds the project root from `$0` some other
> way, finds no project there and fails. Use
> `$PWD` as the project root, and fail if the project isn't there:
>
> ```sh
> [ -f project.godot ] || { echo "gate: run me in the checkout to test" >&2; exit 2; }
> ```
>
> List under `policy` the other files your gate reads from the branch's
> copy, such as helper scripts in another directory or a checker's source,
> as paths from the repository's top, at most 63. `$LANGSPAN_GATE_POLICY`
> names the policy checkout.

A repository whose gate runs only part of its checks can name its full
verifier in `.langspan/promotion.json`, beside `land.json`: the command and the
platform it runs on. See
[A failure the integration branch already has](#a-failure-the-integration-branch-already-has)
for how a landing uses its result.

| Key | Meaning |
| --- | --- |
| `version` | `1`. |
| `onto` | The integration branch. |
| `gate` | The gate command. |
| `policy` | Optional: paths from the repository's top, besides `.langspan/` and the gate script's own directory, that the gate reads from the branch's policy checkout, at most 63. See [Land your own commits under the repository's gate](#land-your-own-commits-under-the-repositorys-gate). |
| `remote` | Optional; default `origin`. |
| `timeout_s` | Optional; default 1800, at most 3600. |
| `close_issue` | Optional: a command run after a landing is pushed, once for each issue a landed commit's message closes (`Fixes #12`, `closes #12`, `resolves #12`; not `Part of #12`), with `{issue}` and `{commit}` in its words replaced. |
| `issue_ci` | Optional command that waits for CI on `main`. Its words must include `{commit}`, the pushed SHA, and can use `{base}`, the revision supplying the policy. Exit zero to run `close_issue`. Failure, interruption or a two-hour timeout leaves issues open. The `Closes-after-green: #12` trailer requires this check. |
| `quarantine` | Optional: a file in the repository, such as `".langspan/quarantine.json"`, that lists flaky tests a landing may fail. See [Quarantine a flaky test](#quarantine-a-flaky-test). |
| Any other key | Refused. |

```json
"close_issue": ["gh", "issue", "close", "{issue}", "--repo", "{repo}", "--comment", "Landed as {commit}."]
```

Both commands can use `{repo}` for the GitHub owner and repository of the landing's push remote.
`land` then prints `Closed #12`, or `Not closed: #12` when the command failed;
the landing stands either way.

```mermaid
flowchart LR
    Commits["commit --mine commits<br/>(or the session's own)"] -->|"cherry-pick in memory"| Onto["Integration branch<br/>as fetched"]
    Onto -->|"push turn, then fetch"| Gate["Gate in its own<br/>checkout of the result"]
    Gate -->|"passes"| Push["Push without force"]
    Gate -->|"fails"| Fail["Last 40 lines, exit 1"]
    Push -->|"branch moved"| Onto
```

*Figure 2. `land` cherry-picks the session's commits in memory onto the
integration branch, runs the repository's gate on exactly that result, and
pushes without force.*

Run `langspan land` with no commits to land your session's own: the commits
`langspan commit --mine` made for this session on `HEAD` (Git's reflog records
the session) that the integration branch has no copy of yet. It names the
session as `--session` does, by default the one running it.

`land` reads `onto` from your `HEAD` commit and the gate from the integration
branch as fetched, so a commit can't change the gate it lands under. It
cherry-picks the named commits in memory onto that branch, leaving out any
whose change is already there. A commit whose parent is the branch's tip, or
the commit before it in the landing, is kept as it is, with its ID. Then it lands them as `land --rebase
--check-again` does: it waits for the push turn (`--wait-s`, default 240),
fetches, runs the gate in a detached checkout of exactly the result, and
pushes without force, combining again when the branch moved.

Landings to the same target in a workspace reuse the gate checkout. LangSpan
discards tracked edits and removes untracked and ignored files there before
the gate runs. Keep reusable build output outside that checkout.

The gate checkout has no untracked or gitignored files. A check that reads
one, such as a list of words that must never be committed or an editor's
import cache, doesn't find it there. If that check skips when the file is
missing, it passes without checking anything. Make such a check fail when
its file is missing. To give a gate a file that isn't committed, keep it
outside the repository and name it by an absolute path. `commit --shared`
also sets `LANGSPAN_GATE_CHECKOUT` to the checkout it commits from, so its
gate can copy files from there; `land` doesn't set it.

A pass of `commit --shared`'s gate is recorded as `land` records its own.
A later `land` whose combined result is exactly that commit's tree, on the
same base and under the same gate policy, reuses it instead of running the
gate again. `commit --shared` fetches the integration branch first. It
runs its gate with that tip as `LANGSPAN_GATE_BASE`, so the gate checks
your unlanded commits too, and records the pass against the tip, when your
branch sits on that tip, with any unlanded commits of yours in between,
and the gate's policy there is the same as at your `HEAD`. So `land A B`
of an unlanded commit `A` and the shared commit `B` on it reuses the pass,
as long as nothing has landed since. When the tip can't be fetched, your
branch doesn't contain it, or an unlanded commit changed the gate's
policy, the gate runs with your `HEAD` as its base, the pass is recorded
against it, and `land` runs the gate itself. The reused pass may have read
files the gate copied from `LANGSPAN_GATE_CHECKOUT`, so a gate that copies
anything more than a cache should not count on that reuse.

Your checkout and index are not changed, so other sessions' uncommitted work
in a shared checkout stays as it is. A replayed commit gets a new commit ID.
When your checked-out branch's tip has exactly the landed commit's
tree, `land` moves the branch to the landed commit, guarded by its old tip,
and says so; nothing in the working tree or index changes. Otherwise the
branch stays where it is, and `land` says why.

### Landings in batches

When you accept a worker's change, submit it for landing in the same step, or
have your review system's completion handler do it. In the registered checkout
run `langspan land COMMIT... --submit --session "$producer" --json` with the
full reviewed commit IDs, oldest first. For a separate clone, fetch the
reviewed commits first. Give each logical change its own submission.
Keep the private JSON receipt path. The producer can exit.
The supervisor runs the repository gate. It makes up to three attempts when
a fetch, connection or push-turn failure interrupts a landing. Each failure
goes in `owner.log` beside the receipt. If the budget runs out before a push,
the receipt records the cause, attempt count and next action.
After a machine restart, repeat the submission with the same session and IDs.
The owner checks the saved push candidate against the fetched destination
before another attempt. For a `push_unknown` receipt, resubmitting the same
IDs checks the destination again.
Submitting the same IDs and producer again returns the current receipt.
If its result is `failed`, the command starts a new submission and returns
its new receipt path. The earlier receipt and log stay at their original paths.

Under `STATE_DIR/land-submissions/WORKSPACE/`, each `receipt.json` identifies
the input commits, producer, target, current turn ticket and result. Times are
Unix milliseconds. `ready_ms` records acceptance at submission, `queued_ms`
the first queue entry and `selected_ms` when the holder first selected it.
`gate_start_ms` and `gate_end_ms` time the latest verification. `gates`
keeps the check ID and times for each attempt, including bisection.
`confirmed_push_ms` records push confirmation or
remote confirmation during recovery. An unobserved phase is null. Join
`commit_oid` to release evidence for the later phases.

A gate as thorough as CI's full lane can take most of an hour, and one
landing runs it at a time. So landings go in batches: each `land` records
its commits, then waits for the push turn, and the landing that gets the
turn gates every recorded landing together, oldest first, in one run.
`land --ready` records every ready handoff's landing before any of them
waits, so they share one run instead of one each.

```mermaid
flowchart LR
    Queue["Landings that waited<br/>during the last gate run"] -->|"one run"| Gate{"Gate passes on<br/>all of them?"}
    Gate -->|"yes"| Push["Push all; each<br/>landing says LANDED"]
    Gate -->|"no"| Halves["Try each half<br/>on its own"]
    Halves --> Gate
    Halves -->|"one landing left<br/>that fails"| Refuse["Refuse only it;<br/>its session is told"]
```

*Figure 3. A failing batch is split in halves until the landing that breaks
it is found; the rest land.*

| Part | Behavior |
| --- | --- |
| Batch | Up to 8 landings, oldest first. A turn runs batches until the holder's own landing is in one, at most 4. |
| Bisection | A batch the gate fails, or one whose commits conflict, is split in halves and each half is tried on top of what landed, down to one landing. That one is refused as it would be alone. |
| Each landing | A process still waiting reads its result when it gets the turn and prints it, `LANDED` included, without a run of its own. A batch carries only landings whose process still waits: one that stopped waiting (exit 7), was killed or was canceled leaves it, as a single landing does. A session whose landing another one ran is also told how it ended. Landing the same commits again reads back a landing that happened, or tries again after one that was refused. |
| Issues | The landing that runs the batch runs `close_issue` for every landing in it. |
| Records | One file per landing under `STATE_DIR/land-batch/WORKSPACE/`, owner-only; results are kept seven days. |

### A failure the integration branch already has

With a separate full verifier in `.langspan/promotion.json`, a selected test
outside quarantine holds the landing even if the base fails. The log reports
the newest applicable full result for the base tree. The base comparison runs
no build. A missing or inconclusive result leaves the failure unexplained.

Record the declared `full` command on its declared platform with
`langspan check run WORKSPACE --name full-gate -- COMMAND...`.
Use the verifier's exact arguments in a checkout of the base. Both passing
and failing records can explain a refusal.

For repositories with one gate, the base comparison works as follows.

While the integration branch itself fails a test, every landing's gate fails
on it too. `land` refuses a landing only for a failure it adds: the gate names
the tests it failed, and `land` asks the base, the integration branch's commit
the landing goes on, whether it fails them too.

```mermaid
flowchart LR
    Gate{"Gate on the landing"} -->|"passes"| Push["Lands"]
    Gate -->|"fails, naming<br/>only tests"| Base{"Does the base<br/>fail each of them?"}
    Gate -->|"fails without<br/>naming tests"| Refuse["Refused"]
    Base -->|"yes"| Push
    Base -->|"no, or it can't say"| Refuse
```

*Figure 4. A landing that fails only the tests its base fails lands.*

| Part | Behavior |
| --- | --- |
| Naming failures | `land` sets `LANGSPAN_GATE_FAILURES` to an empty file. A gate that fails only on tests writes their names there, one per line. A file left empty means a failure the gate could not name, such as a build or lint error, and the landing is refused as before. |
| Asking the base | The gate runs once on the base in a checkout of its own, with `LANGSPAN_GATE_ONLY` naming the tests to run, and fails on those it names. A gate that ignores `LANGSPAN_GATE_ONLY` and runs everything gives the same answer, more slowly. |
| Once per base | What the base fails is kept under `STATE_DIR/land-gate-base/`, by commit ID, owner-only; the newest 64 commits are kept. The next landing on the same base runs nothing more on it. |
| Result | The landing's check is recorded as passed, its command ending `# failed only on N test(s) the base COMMIT fails too`; the gate's log lists the names after the base's output. |

### Quarantine a flaky test

A test that fails under load but passes on the base would refuse every
landing until someone fixes it. A quarantine lets landings continue for up to
14 days while the fix is tracked. Name the file in `land.json`
(`"quarantine": ".langspan/quarantine.json"`) and list each test as the gate
names it, with its open issue and its last day (UTC):

```json
{"version": 1, "tests": [
  {"test": "langspan::awareness graph::a_flaky_test", "issue": 1134, "expires": "2026-12-18"}
]}
```

`langspan setup repository --quarantine` adds an empty one when it creates `land.json`.
If you accept, it names `.langspan/quarantine.json` in the policy and
creates that file with an empty `tests` list, or keeps one that exists.
For a repository that already has a policy, setup shows its quarantine
file, or `Off` with the key to add. Setup never edits an existing policy.
Commit both files on the integration branch. To quarantine a test, land a
commit that adds its entry. To end the quarantine, land the fix together with
a commit that removes the entry.

| Part | Behavior |
| --- | --- |
| Where it is read | From the integration branch the landing goes onto, never from the commits being landed. A landing that adds an entry takes effect for the landings after it. |
| A listed test fails | The gate still runs it. The landing output and log name the failure, issue and expiry. If every named failure is quarantined, the landing proceeds without a base run. Removing an entry makes that test blocking again under two-tier verification. |
| Expired, too far ahead, or issue not open | The check fails before the gate runs, and the log says which entry and what to do: fix the test and remove the entry, or set an expiry at most 14 days ahead. A landing that removes the entry lands. |
| Issue state | Read with `gh issue view N --json state` in the checkout. When `gh` can't say, the test isn't quarantined in that run, and the log says so. |
| Limits | At most 64 tests; unknown keys are refused. |

Use it for a test with a recorded flake under load, never to admit a new
failure: a quarantined test that fails on every landing still needs its fix
before the entry expires.

| Result | Output | Exit |
| --- | --- | --- |
| The gate fails | The first errors, the failure outcome and the path to this run's log. | 1 |
| A conflict | The hunks. | 2 |
| Landed | `LANDED COMMIT on REMOTE/BRANCH` | 0 |
| No running coordinator | Nothing lands. | |

Open the log named in the landing result to read that gate's output after
another landing runs. Each run has a private directory named for its start
time and combined tree. At the next run, LangSpan prunes logs older than
seven days and keeps at most 64 runs per workspace. The path
`STATE_DIR/land-gate-WORKSPACE.log` always shows the latest gate output.
Run `langspan land-queue WORKSPACE --onto BRANCH` to see recent failures,
including the test names the gate reported and its first error lines.

`--session ID`
names the session holding the turn (default: the one session running `commit
--mine` here), and `--json` prints the configuration, the log's path and the
landing's result. See
[ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md).

Have one queue advance each batch. During coordinator recovery, pause its
consumer. Resume after the coordinator answers and you have checked the
remote and queue for the previous outcome.

After fetching, compare local patches with the remote integration branch.
For example, `git cherry origin/main` marks equivalent patches with
`-` and unmatched patches with `+`. Inspect each candidate before landing.
A cherry-pick changes commit IDs, so a commit range alone can include work
already landed.

## An agent's push to the default branch

An agent's `git push` that would update the remote's default branch (the branch
`REMOTE/HEAD` names) does not go out. Git's `pre-push` hook refuses it, every
time, with the landing command to run instead:

```text
LangSpan: push routed to landing. Run `langspan --state-dir DIR land WORKSPACE --onto main --name CHECK refs/heads/feat --apply --rebase --check-again -- TEST_COMMAND` ... main is the default branch of the remote, and a push to it goes through landing: ...
```

```mermaid
flowchart LR
    Push["git push"] -->|"pre-push hook"| Refs["The refs Git<br/>is about to update"]
    Refs -->|"nothing to refuse,<br/>or a person's push"| Pass["Goes out"]
    Refs -->|"an agent's, to the<br/>default branch"| Routed["Refused: run land instead"]
    Refs -->|"an agent's, deletes<br/>or overwrites"| Refused["Refused, saying why"]
```

*Figure 5. Git tells LangSpan which refs a push would update, just before it
sends anything. Only an agent's push is ever refused.*

The agent fills in a check name and the project's test command. The branch is
named in full (`refs/heads/feat`), so a tag of the same name is never landed in
its place.

### Set it up

`langspan install --apply` adds the hook to your Git settings (`~/.gitconfig`),
where Git 2.54 and later runs it for every repository, beside a repository's own
hooks. An older Git needs a file in each repository. Where that is needed, or the
machine has more than one Git (a Mac with Homebrew's has two), the first agent
session in a repository writes `.git/hooks/pre-push`. To write it yourself, or
if you have not run `langspan install`:

```sh
langspan git-hook install pre-push --apply
```

A hook of your own stays as it is, and so does a hooks folder outside `.git`
(`core.hooksPath`). There, if an older Git may run, the command exits 1 and
prints the lines to put first in your hook. Git LFS keeps working: LangSpan's
file runs its hook too. `langspan uninstall --apply` removes all of it.

### What an agent's push is refused for

| Refused | Example |
| --- | --- |
| It updates the default branch | `git push origin main`, `git push origin feat:main`, also with `-n` |
| It deletes a branch or tag | `git push --delete origin feat`, `git push origin :feat` |
| It overwrites commits or a tag | `git push -f origin feat` after a rebase |
| It pushes every branch | `--all`, `--branches`, `--mirror` |
| It goes round the hook | `--no-verify`, `git -c core.hooksPath=…`, `GIT_CONFIG_…=…`, `HOME=…`, `env -i`, `sudo`, `git send-pack`, `jj git push`, `alias g=git; g push` |
| It may run another Git, in a repository without LangSpan's hook file | `PATH=… git push`, `command -p git push`, `xcrun git push`, `/usr/bin/git push` |
| Its remote is a mirror | `remote.origin.mirror=true`: the push would delete every branch you do not have |
| It may, as an option is not in the text | `git push $X`, `git push origin "$BRANCH"`, `xargs git push`; write `git push -- origin "$BRANCH"` |
| The hook is not set up | the reply names the command above |

Words are never a push: mention `git push` in a commit message, a note, a
heredoc, a search or a file name. A push you type with `!` inside an agent's
session counts as the agent's. So does one from a program without a terminal that
an agent started, such as an editor: push from a terminal instead.

### What is never refused

| Push | Result |
| --- | --- |
| From your own terminal | Goes out. |
| To another branch, adding commits | Goes out. |
| To a URL no remote has, or with no `REMOTE/HEAD` | Goes out, unless it updates a `main` or `master` the remote already has. Record another default branch with `git remote set-head origin --auto`. |
| From a repository in a temporary folder to a remote in one, as a project's own tests make them | Goes out. Temporary folders are the system's (`TMPDIR`) and `/tmp`. |
| With `git config langspan.defaultBranchPush direct` set in the repository | Nothing is refused; agents push the default branch directly. |

A merge made on the server (`gh pr merge`) never reaches the hook. Use the
server's branch rules for it.

See "Routing an agent's push" in
[ADR 0007's decision](../adr/0007-check-evidence-integration-and-landing.md#decision).

See
[ADR 0007](../adr/0007-check-evidence-integration-and-landing.md) for command
syntax, input limits, and the gap between a successful push and recording it
locally. `langspan_land` lands a checked tree for an agent over MCP.

## Check that it worked

Run `langspan check run WORKSPACE --name tests -- COMMAND`. It shows the
recorded result and the tree it ran on. After a landing, `land` prints `LANDED COMMIT on
REMOTE/BRANCH`.

## Next steps

- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
