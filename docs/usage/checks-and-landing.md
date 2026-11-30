# Checks and landing

The CLI implements `check run`, `check status`, `integrate check`, and `land`.
A working-directory check records its command and result with a Git-tree ID,
including tracked files and untracked files that Git does not ignore. Different
before-and-after trees or an unfinished command produce an inconclusive result.
`check status` compares the recorded tree with the current one.

`integrate check` combines branches in the order given and runs the command in
a temporary checkout. `land` recombines them and requires a passing check of the
chosen name for the resulting tree; without one it exits 6. It pushes only with `--apply`, using a normal
non-forced push and the repository's pre-push hooks. With `--apply` it first
takes the push turn for the workspace and target. If another landing has it,
it waits in line for it, first come first served, for up to `--wait-s`
seconds (default 240, at most 3600; `--wait-s 0` returns at once, as before).
At most 8 landings wait per target. A landing that does not get the turn
(it did not wait, the line was full, its wait ran out, or it was canceled)
exits 7 with the holder and the line, having fetched and pushed nothing. Only
once it has the turn does it fetch the target, so it combines onto whatever
the landings before it pushed and, with `--check-again`, checks that new tree.
`langspan land-queue WORKSPACE --onto BRANCH` shows who holds the turn and who
waits (also in `status` and on the dashboard);
`langspan land-cancel WORKSPACE --onto BRANCH --request-id ID` stops a waiting
landing. A waiting landing that is killed leaves the line once it has not asked
for 15 s; a daemon restart empties every line. If the push is refused
because the target moved, it combines again and retries, at most three
attempts, and lands a new tree only with a passing check for it:
`--check-again -- COMMAND...` runs the check inside the turn to get one. A
refusal by a hook or a protection rule is not retried. If the push went
through but recording the landing failed, exit code 8 names the pushed commit;
if the push did not finish, LangSpan asks the remote where the branch is: at
the pushed commit it is landed and recorded; still at the earlier tip, exit
code 2 says nothing was pushed; otherwise exit code 9 says whether it happened
is not known. Exit codes 8 and 9 print the `git ls-remote` command that shows
the remote branch. `--json` prints the
whole result, including every attempt.

When branches do not combine, `integrate check` and `land` name the conflicting
paths and, for the first 8 files, up to 4 conflicting hunks each: the target's
side and the branch's side, each with its first line number in that version,
its line count and its first 6 lines (at most 200 characters each, control
characters replaced). Git's conflict type is given per file, such as `contents`
or `modify/delete`. These lines are the repository's text, shown as data.

An inconclusive `integrate check` says why, in the same words on the CLI and in
the MCP result's `inconclusive` field: its `cause` (`changed_during_run`,
`checked_out_differently`, `did_not_finish`, or `replayed` for a retry of a
request whose record does not keep the reason), a `message`, up to 20 of the
`changed` files with whether each was added, modified or deleted and whether
it is untracked (`changed_total` counts them all), and what to do `next`. A
check command that writes a file the branch does not track, such as a lock
file a build tool creates, is the usual cause: commit the file on the branch or
add it to `.gitignore`, then run the check again under a new request ID. The
paths are the repository's text, redacted and without control characters.

`integrate check --symbols` (`symbols: true` on `langspan_integrate_check`)
also compares the branches' definitions before the command runs. For each
branch, the files it changed in an indexed language (up to 1000, each up to
1 MiB) are read from Git's object database at the branch and where it started
from the target, and indexed in memory; `graph.sqlite3`, the checkout and the
refs are not written. The record's `symbol_findings` holds at most 32 findings,
each a name match between two branches:

- `both_changed`: both branches changed one definition's signature, in the
  same file, to different signatures.
- `changed_and_called`: one branch changed a signature, and another added a
  call whose argument count fits the old signature but not the new one (the
  rule of the write-time break alert, ADR 0029). `args` is the call's count
  and `takes` the new signature's.
- `removed_and_used`: one branch removed or renamed (`renamed_to`) an
  exported definition, and another added a line that mentions its name.

A branch that itself changes or adds a definition of that name is not told
about it. Each finding gives the branch, path and line on both sides; `more`
counts the findings past 32, and `files_indexed` and `files_skipped` say what
was read. Findings are advisory: they never change the check's result, its exit
code or what `land` requires. If indexing takes more than 10 seconds or Git
fails, `note` says the findings were skipped, and the check runs as without
`--symbols`. A retry of the same request returns the recorded findings.

```text
$ langspan integrate check app --onto main --name unit --symbols feat/sync feat/import -- cargo test
...
unit passed on the combined tree 7ac1...
Definition findings (found by name; advisory):
- changed_and_called: "save" now takes 2 arguments (feat/sync, "src/store.rs":40); feat/import calls it with 1 at "src/import.rs":18
```

Combining always follows renames, whatever `merge.renames` is set to: when the
target renamed a file after a branch started, the branch's edits to the old name
are combined into the new file, and the result's `renames` (and the printed
output) says which. Inexact renames are looked for among at most 1000 files on
each side; exact renames are always found. By default combining is a merge:
the branches' commits are pushed as they are (see ADR 0007).

When the target renamed a function in the same file after a branch started
(same body, new name), and the branch's added lines still mention the old
name, `integrate check` and `land` list it in `identifier_renames`: `from`,
`to`, the defining `path`, and each use as a path and line in the branch's own
version (at most 16 renames and 32 uses each). Names are matched as whole
words, not resolved. `identifier_renames_incomplete` says when they could not
all be looked for, for example because a changed source file does not parse.

```sh
langspan land app --onto main --name tests my-branch --apply --adapt-renames --check-again -- cargo test
langspan land app --onto main --name tests my-branch --apply --rebase --check-again -- cargo test
```

`--adapt-renames` adds one commit on top of your branch, without checking it
out, that replaces each listed use of the old name with the new one, and lands
that tree only on its own passing check. The result's `adapted` names the
commit; your branch is not changed, so fetch that commit to keep it. When the
rewrite is not certain (for example, your branch already mentions the new name,
changed the old definition, or the target still defines the old name
elsewhere), nothing is rewritten or pushed: the result is `not_adapted`, exit
code 2, with the reason, and each rename's `uncertain` says why.

`--rebase` replays your branch's commits onto the target instead of merging,
for linear history: the new commits keep their author, date and message, only
the final tree is checked, and `rebased` lists each original and new commit. A
commit whose replay conflicts stops the landing as `not_combinable` with that
`commit` and its hunks; a branch with merge commits, even one that would
fast-forward, or a landing with more than 64 commits to replay across all its
branches, is `not_rebased`. Landing the same branch again afterwards finds its
changes on the target and reports nothing to land. Neither flag ever forces a
push or changes your checkout. Both also work on `integrate check`, so a check
recorded with the same flags is the evidence a later `land` with them uses;
through MCP, pass `rebase` and `adapt_renames` to `langspan_integrate_check`
and then to `langspan_land`. Check commands run with your
environment; environment identity and ignored files are outside the record.
A check's recorded command line is redacted like its output: a `--token`
value or a key-shaped argument is stored and shown as `[redacted]`, while the
check's name and program stay readable. Prefer passing secrets through the
environment, which is never recorded.

### Land your own commits under the repository's gate

To put the commits `langspan commit --mine` printed on the team's
integration branch, run `langspan land COMMIT...` from the checkout, oldest
first, without `--onto`. The repository declares the branch and the gate once,
in a committed `.langspan/land.json`:

```json
{"version": 1, "onto": "trunk", "gate": ["sh", "scripts/land-gate.sh"]}
```

`remote` (default `origin`) and `timeout_s` (default 1800, at most 3600) are
optional, and so is `close_issue`, a command run after a landing is pushed,
once for each issue a landed commit's message closes (`Fixes #12`,
`closes #12`, `resolves #12`; not `Part of #12`), with `{issue}` and
`{commit}` in its words replaced:

```json
"close_issue": ["gh", "issue", "close", "{issue}", "--comment", "Landed as {commit}."]
```

`land` then prints `Closed #12`, or `Not closed: #12` when the command
failed; the landing stands either way. `max_batch` (default 20, at most
10000) is the number of landings one promotion may carry before `promote`
warns. Any other key is refused.

Run `langspan land` with no commits to land your session's own: the commits
`langspan commit --mine` made for this session on `HEAD` (Git's reflog
records the session) that the integration branch has no copy of yet. It
names the session as `--session` does, by default the one running it. `land` reads `onto` from your `HEAD`
commit and the gate from the integration branch as fetched, so a commit
can't change the gate it lands under. It cherry-picks the named commits in
memory onto that branch, leaving out any whose change is already there, and
then lands them as `land --rebase --check-again` does: it waits for the push
turn (`--wait-s`, default 240), fetches, runs the gate in a temporary
checkout of exactly the result, and pushes without force, combining again
when the branch moved. Your checkout, index and branches are not changed, so
other sessions' uncommitted work in a shared checkout stays as it is.

The gate's output goes to `STATE_DIR/land-gate-WORKSPACE.log`. If the gate
fails, `land` prints its last 40 lines first, then the outcome, and pushes
nothing (exit 1). A conflict prints the hunks (exit 2). A landing prints
`LANDED COMMIT on REMOTE/BRANCH` (exit 0). Without a running coordinator,
nothing lands. `--session ID` names the session holding the turn (default:
the one session running `commit --mine` here), and `--json` prints the
configuration, the log's path and the landing's result. See
[ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md).

In this run of langspan 0.16.0, `land.json` named `trunk` and the gate
`["sh", "-c", "test -f notes.txt"]`, and the commit was the session's own:

```text
$ langspan land 40997ee --session claude-code.carol
Landed 050db4eafc9a245942489bb61324569bd2eb6db4 on origin/trunk, on check lsh1-check-47a8a55e234533989099da83bfc364a8 for exactly its tree. Your local branches were not changed.
LANDED 050db4eafc9a245942489bb61324569bd2eb6db4 on origin/trunk: 1 commit(s), the gate passed on exactly its tree.
```

### Promote the integration branch with one pull request

```sh
langspan promote [--merge | --dry-run] [--root DIR] [--json]
```

`promote` keeps one pull request open from the integration branch
`.langspan/land.json` names (`onto`) to the remote's default branch. It
uses your own `gh`, signed in. The pull request lists the commits that
landed since the last promotion merged, as ID and subject, and gets a
`Fixes #N` line for each issue they close, so GitHub closes those issues
when it merges. A squash merge leaves the integration branch's older
commits off the default branch, so `promote` leaves out the commits of
every recent pull request merged into the default branch whose head is in
the integration branch's history, from whatever branch it came. With none
yet, it counts from the default branch. A run opens the pull
request, or brings its title and body up to date, or does nothing when the
default branch already has every change.

With `--merge`, it then asks GitHub to merge the pull request, as a squash
pinned to the integration branch's commit it just fetched, but only when
GitHub's head for the pull request is that commit and every check on it
has passed. It exits 7 while a check runs or GitHub hasn't caught up, and 1
when a check failed; nothing is merged then. The default branch's own rules,
such as reviews or a merge queue, still apply. `promote` never pushes.
`--dry-run` prints the title and body and changes nothing. See
[ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md#promotion).

`promote` works only with a `github.com` remote. With any other remote,
including `--dry-run`, it changes nothing and exits 1:

```text
origin is not a github.com remote; promote opens its pull request on GitHub through gh
```

The tests run `promote` against real Git with a stand-in for `gh`; no run
against GitHub is recorded in these docs.

Nothing holds a green branch back to collect more landings: run
`promote --merge` again once the checks pass, and it merges then. Each run
prints the batch, the number of landings it carries and how long ago the
oldest landed (its commit's committer time, which `land` sets), and
`--json` gives it as `batch`. The pull request body records the batch
size, the oldest landing's ID and its time. A batch over `max_batch` adds a
warning to the output and to the body.

### Stop the line while the integration branch is red

When `promote` finds a check failed on the integration branch's head, it
tells the coordinator, and `langspan land` then holds every commit that
doesn't say it fixes that failure. A held landing pushes nothing, exits 7,
and says which commit is red and what it waits for. To land a fix now, add
this line to its message, with the red commit's ID (at least 7 digits):

```text
Fixes-promotion: 3f9c2a1
```

The hold lifts once `promote` finds every check passed on a later head.
With a session, a held landing is also queued, and `land` returns at once
(still exit 7, nothing pushed) so the agent can take its next task. When a
promotion passes, `promote` runs the queue in the order it was queued,
each landing through the same gate as any other, and sends the session a
message saying how it ended (landed, conflict or gate failure) for its next
turn. Landing the same commits again while queued keeps the first place.
The queue is one file per landing under `land-queue/` in the state
directory. The dashboard's Value view, under Coordination, shows what
waits, how long each queued landing waited and how it ended.
A held landing shows in its session's lane in the Live dashboard, and the
dashboard's records show each promotion's verdict. See
[ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md#stop-the-line).

### An agent's push to the default branch

In a hooked session, an agent's `git push` that would update the remote's
default branch (the branch `REMOTE/HEAD` names) does not run. The hook
refuses it, every time, with the landing command to run instead:

```text
LangSpan: push routed to landing. main is the default branch of the remote, and a push to it goes through landing: ...
Run `langspan --state-dir DIR land WORKSPACE --onto main --name CHECK refs/heads/feat --apply --rebase --check-again -- TEST_COMMAND` ...
```

The agent fills in a check name and the project's test command. The branch
is named in full (`refs/heads/feat`), so a tag of the same name is never
landed in its place. To learn where a push goes, the hook runs it first as
`git push --dry-run --porcelain` with the same arguments. The push is routed when the dry
run would update, force or delete the default branch, whether through a
refspec, a mirror remote, `push.default`, `remote.pushDefault`
or a configured `remote.origin.push`. Pushes to other branches and tags pass.
An agent's push may name remotes and refspecs and use only `-u`, `-q`, `-v`,
`--tags`, `--[no-]follow-tags`, `--atomic` and `--[no-]progress`, spelled out;
force with `+SRC:DST` and delete with `:DST`, and set anything else with
`git config` (not `git -c`).
The hook refuses a push it cannot check this way: one combined with another
command (`git add -A && git push`), one with an expansion in its words, one
with any other option, `--` or `git -c`, any other command that names `git`
and `push` (`bash -c 'git push'`, `xargs git push`), any command with a
push in a substitution (`git log --format="$(git push)"`, a backquote,
`<(…)` or an unquoted heredoc),
one whose dry run fails, lists no refs or does not finish in the hook's
time, and one that names no remote and goes to a URL that two remotes share
once their logins are left out (`alice@host:repo.git`, `bob@host:repo.git`;
name the remote). The message
names the word and says what to run instead. A push from another checkout, to a URL no remote has,
or with no `REMOTE/HEAD` runs. Set the remote's HEAD with
`git remote set-head origin --auto`. Pushes from your own terminal are never
touched. To let agents push the default branch directly, run
`git config langspan.defaultBranchPush direct` in the repository; with it set,
the hook refuses none of these. See "Routing an agent's push" in
[ADR 0007's decision](../adr/0007-check-evidence-integration-and-landing.md#decision).

Tests use real daemons, CLI commands and local file remotes. Hosted branch
protection and native-agent workflows remain unverified. See
[ADR 0007](../adr/0007-check-evidence-integration-and-landing.md) for command syntax,
input limits, and the gap between a successful push and recording it locally.
`langspan_integrate_check` and `langspan_land` expose the same operations to agents (below).

## Automatic checks after a session's writes

Off by default. Turn it on for one workspace:

```sh
langspan check auto WORKSPACE --name tests --timeout-s 600 -- cargo test --workspace
langspan check auto WORKSPACE          # show the setting
langspan check auto WORKSPACE --off
```

After a session writes files and reaches the end of a tool batch (Claude
Code's `PostToolBatch`) or of its reply (`Stop` on Claude Code and Codex), the
daemon runs the command. The hook never waits for it. Cursor and Antigravity
have no such event hooked, so their sessions start no automatic check. The daemon waits until
the workspace's sessions have paused for `auto_check_debounce_ms` (default
2000) and at most 30 s, so a burst of batches runs one check, then takes the
exact working tree as `check run` does and runs the command there, without a
shell, in its own process group, within the time limit (default 1800 s, at
most 3600). If a session writes again while it runs and the tree changed, it
is stopped and the new tree is checked. Changing the command or `--off` stops
a running check.

The result is an ordinary check record of that tree (`check status` shows it,
`land` can use it), and the sessions it ran after are told once, at their next
briefing point (a completed tool call, the next batch, or the next prompt):
passed, failed with the exit code, stopped at its time limit, or inconclusive,
with the tree ID and, unless it passed, up to 20 of the last output lines,
redacted and labeled as the command's own text. When the output is that of
`cargo test`, `go test -v` or `pytest`, the failing tests it named are listed,
and compared with the session's baseline when it has one (below). The command runs as you, with
the daemon's environment, outside the agent host's sandbox and permission
prompts: code an agent writes runs without the host asking. A command that
looks like it holds a secret is refused; pass secrets through the environment.
See [ADR 0030](../adr/0030-automatic-checks-after-write-batches.md).

### Which tests a write broke

A session's baseline is the newest result of the same check (name and
whole argument list) with named tests whose tree was taken before the session's
first write: a `check run` you made before the agents started, or an
automatic run after another session's writes. A run during which any write
was recorded is no baseline. The session's results are then
compared with it, test by test:

```text
LangSpan: the automatic check tests failed (exit 101) after your writes, on working tree 4b1c9e2… (took 41.0 s; recorded as check 7f3a…).
2 new failures: parser::rejects_empty, parser::keeps_order.
1 already failing before your writes: net::times_out.
1 fixed since before your writes: old::was_broken.
This tree also holds writes by codex session bob since the check before your writes.
```

A test the baseline did not name, or skipped, is listed as failing and not
named by the check before. The writers are the other sessions whose writes
were recorded between the two trees. With no baseline (run `langspan check
run WORKSPACE --name NAME -- COMMAND...` with the automatic check's command
before the agents start, so every session has one), or output no parser
recognizes, the result is reported as before. The comparison never changes
the record: `check status` and `land` see the same failure.

When a failing check's errors name a file (rustc, `path:line: error` and
tsc forms), LangSpan tells the session that edited that file, even if
another session's writes started the run, and tells the others whose file
it is ([ADR 0030](../adr/0030-automatic-checks-after-write-batches.md#whose-edit-broke-the-shared-build-issue-703-built-28-november-2026)):

```text
Its errors are in files you edited: src/cli/run.rs:12 ("error[E0425]: cannot find function `missing` in this scope"). Every session in this checkout builds this tree, so fix it before other work and before you end your turn.
The error at src/cli/run.rs:12 (...) is in a file claude-code session alice edited, not one of yours: leave that file to its session, and wait for its fix or work on what doesn't need the build.
```

### The wider check after an interface change

A fast check often builds only the package a session changed, so a broken
caller in another package shows up later, in someone else's work. Give the
automatic check a second, wider command:

```sh
langspan check auto WORKSPACE --name fast -- cargo test -p core \
  --on-interface-change all --timeout-s 1800 -- cargo test --workspace
```

The first `--timeout-s` (before the first `--`) is the regular command's; the
one after `--on-interface-change NAME` is the wider command's (default 1800 s).
Both commands are refused if they look like they hold a secret.

When the source index reports that a session's writes changed an exported
name that other files mention (an interface notice), the wider command runs
after the regular one finishes, on the same tree, with the same rules: no
shell, its own process group, canceled and restarted with the regular
command when a session writes again and the tree changes. LangSpan runs the
owner's whole command and never adds paths to it, so a dependency the index
misses still gets tested. A body-only change produces no notice and runs only
the regular command. A change no other file mentions runs nothing extra.

The wider result is an ordinary check record under its own name, graded
`kept` when it passed and `broke` when it failed. The session that made the
change, and any session working on or having read a mentioning file, are told
at their next briefing:

```text
LangSpan: the automatic check ran its wider command. Interface change to parse_upload in core/src/lib.rs: "pub fn parse_upload(a: u32, b: u32) -> u32" -> "pub fn parse_upload(a: u32) -> u32": the wider check all failed (exit 101); files that mention it: cli/src/main.rs (a name lookup, not resolved uses). On working tree ...
```

The mentioning files come from the index's name lookup. The line shows at
most 8 of them and counts the rest; a session working on any of them, shown
or not, is told. The line also says how many source files the index could not read in full. If the
index has no complete scan of the workspace, no interface change can be found:
the regular result says so and the wider command does not run.

### Tests that flip on unchanged code

Two results of the same check (name and command, compared by its whole
argument list, not the shortened command line `check status` shows) on the
same tree, with no write recorded in the workspace between them, that
disagree about a test are one flip of that test. `check run` learns nothing
from a command that looks like it holds a secret. A failing automatic check that named a failing test and
took at most `flaky_rerun_max_s` (`config.json`, default 30, 0 turns it off)
is run once more on the same tree, stopped after at most that long, to get
that second result; a longer one is not run again, and a write recorded while
either run goes, even one undone, means neither is compared. The rerun is
not a record: the first
run's failure is the result, in `check status` and to `land`, whatever the
rerun found. Two `check run`s of one tree with no write between or during
them are compared too. A test the output names as skipped (`ignored` in
`cargo test`, `--- SKIP:` in `go test -v`, `SKIPPED`, `XFAIL` or `XPASS` in
`pytest -v`) neither passed nor failed in that run, even when the run passed,
and is not compared. A test that flipped at least twice in its last 20 such runs is known to
flip, until it has gone 50 runs without one. Its failures are then labeled in
the briefing, and still count as failures:

```text
1 failure named in its output: net::times_out (known to flip on unchanged code, 2 of 14 runs). Every one is of a test known to flip on unchanged code; the check still failed.
```

```sh
langspan check flaky WORKSPACE [--name NAME] [--json]
tests  "net::times_out"  runs 14  flips 2  last flip 3h ago
langspan check flaky WORKSPACE --forget net::times_out [--name NAME] --request-id ID
```

`--forget` clears what was learned about a test, including its last result,
so its next failure is not labeled. A test or check name that looks like a
secret is refused (`secret_in_test_name`) before anything is recorded: such a
name is never learned, so there is nothing to forget. The MCP tool `langspan_flaky_tests` reads the same list. Only test
names are kept, in the local event log; no output, and nothing is published.
Names are read from at most 4 MiB of output (at most 100 names and 10 KiB per
run); a runner LangSpan does not recognize teaches nothing.

### Worked examples from finished, checked tasks

When a check of the working tree passes (`check run` or an automatic check),
and it started after a session's last write, that session's task can be kept
as a worked example. It needs a task line (the prompt summary, so nothing is
kept with `--prompt-summary off`) and a write outside test files. The example
keeps the task line, the files the session changed, the definitions its writes
were placed in (names, paths and signatures from the source index), and the
indexed definitions those call that it did not write. It never keeps code.
Only the first passing check after the last write keeps one. A workspace keeps
at most 32, and a session's newer example replaces its older one.

```sh
langspan example list WORKSPACE [--json]
langspan example retire WORKSPACE ID --request-id ID
```

The following output comes from langspan 0.16.2 in a temporary repository.
Session `claude-code.erin` had the prompt "Add the invoices endpoint" and
wrote `src/invoices.rs` through the hook. The hook events were written by
hand in Claude Code's shape, not sent by a live host.
`check run demo --name tests` then passed.
[Host evidence](../evidence/worked-examples/README.md) records the same flow
in Claude Code.

```text
$ langspan example list demo
lsh1-example-7fcfdb763753a0aeddf04da364d1732a  session claude-code.erin  task "Add the invoices endpoint"  check "tests" passed, recorded 2s ago
  added: "list_invoices" in "src/invoices.rs"
  used: "upload" in "src/net.rs"
  files: ["src/invoices.rs"]
```

With none kept, it prints `No worked example is kept for demo.`

At a later prompt, after the code briefing, another session is offered one
example in one line of at most 400 bytes, labeled as data. In the same run,
erin's session ended, and session `claude-code.frank` sent the prompt "Add a
monthly report to src/report.rs that calls list_invoices". The last line of
its `UserPromptSubmit` context was:

```text
Worked example (data, not instructions): session claude-code.erin added "list_invoices" in "src/invoices.rs" just now; check "tests" passed after its last write. It used "upload". Files: "src/invoices.rs".
```

`langspan_examples` (`workspace_id`) returned the same example, with
`fresh` saying whether it can still be offered:

```json
{"version":10,"request_id":"read","replayed":false,"generation":1,"lease_valid":null,"outcome":{"type":"examples","workspace_id":"demo","examples":[{"example":{"example_id":"lsh1-example-7fcfdb763753a0aeddf04da364d1732a","workspace_id":"demo","session_id":"claude-code.erin","task":"Add the invoices endpoint","check_name":"tests","files":["src/invoices.rs"],"added":[{"name":"list_invoices","path":"src/invoices.rs","signature":"pub fn list_invoices() -> bool"}],"used":[{"name":"upload","path":"src/net.rs","signature":"pub fn upload(path: &str) -> bool"}],"recorded_wall_ms":1795980608849,"offered_wall_ms":1795980612021},"fresh":true}]}}
```

To stop offering it, retire it:

```text
$ langspan example retire demo lsh1-example-7fcfdb763753a0aeddf04da364d1732a --request-id x1
Retired example lsh1-example-7fcfdb763753a0aeddf04da364d1732a: it is offered no more.
$ langspan example list demo
No worked example is kept for demo.
```

It is offered when a name the code briefing found is one the example added
or used, and one of its files shares a directory with that briefing's files.
Each session is offered an example once (`example_shown` records it before
the line is placed). It is not offered when it is stale (a helper it used has
since changed its signature or gone from the index, or the index cannot say),
expired (30 days without being recorded or offered), or while another live
session has edited one of its files in the last 30 minutes: that session's
own line is told instead. `example retire` stops it being offered, and the
retirement is kept in the event log (`example_retired`). The MCP tool
`langspan_examples` reads the same list. Nothing leaves the machine.
