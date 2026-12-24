# Commits in a shared checkout

**For:** developers whose agents share one checkout and one Git index, and
who want each session to commit only its own work.
**Covers:** the commit guard, `commit --mine` and `status --mine`,
`check --mine`, `ship`, `catch-up`, `adopt`, how formatters keep
authorship, and the Git `pre-commit` hook.
**Before you start:** hooks installed for your agents
([connect a native agent](connect-a-native-agent.md)) and a running
coordinator ([start the coordinator](start-the-coordinator.md)).

## The commit guard

When several sessions work in one checkout they share one Git index, and a
commit takes whole files. The shell pre-tool hook (Claude Code and Codex
`Bash`) holds a command that would stage or commit another
live session's uncommitted changes.

```mermaid
flowchart LR
    Cmd["git add or git commit<br/>in an agent's shell"] -->|"pre-tool hook"| Guard["Commit guard:<br/>line journal of those files"]
    Guard -->|"another live session's<br/>uncommitted changes"| Held["Held once: denied_commit"]
    Guard -->|"own, ended or no<br/>session's changes"| Run["Runs"]
    Held -->|"same command again"| Run
```

*Figure 1. The commit guard reads the line journal for the files a command
would take, and holds it once when another live session's uncommitted changes
are among them.*

| Held | Not held |
| --- | --- |
| `git add -A`, `git add .`, `git add -u`, `git add PATH…` | Changes no session made (your own editor). |
| `git commit -a`, `git commit PATH…` | This session's own changes. |
| A plain `git commit` while the index already holds such changes | Changes of sessions that have ended. |

The reason names the other session and its files and lines, and gives the
options. The same command run again is not held: each is held once, so the
choice stays with the agent and the owner. The hold has the same text and
coverage, `denied_commit`, on every host.

The guard reads the line journal only for the files the command would take,
so its time grows with those files, not with the journal. It makes no
decision, and the hook's detail says which, when:

- the coordinator is down;
- a Git listing is over its bounds (16 MiB of diff, 1,024 untracked files);
- the hook deadline is reached.

## Commit only what this session wrote

To commit only what this session wrote:

```sh
langspan commit --mine -m "Fix the parser" [--session ID] [--root DIR] [--json]
```

Repeat `-m` or `--message` to add paragraphs in order, with a blank line
between them.

```mermaid
flowchart LR
    Journal["Line journal"] -->|"whose lines"| Plan["Plan: own files whole,<br/>own hunks of mixed files"]
    Head["HEAD"] -->|"private index"| Plan
    Plan -->|"your identity and Git hooks"| Commit["Commit"]
    Commit -->|"no other commit landed"| Moved["Branch moves"]
    Commit -->|"another commit landed"| Again["Planned again once,<br/>or refused, nothing lost"]
```

*Figure 2. `commit --mine` builds the commit from `HEAD` in a private index,
from the session's own lines only, and moves the branch only if nothing else
landed meanwhile.*

Files whose every change is the session's are committed whole; in a file that
also holds another session's changes, only its own hunks. The commit is built
in a private index from `HEAD`, so nothing anyone else staged rides along, and
made with your identity and Git hooks.

The branch moves only if no other commit landed meanwhile. If one did, the
session's changes are planned again on top of it once, or the command refuses
and nothing is lost. Everything else stays as it was, staged or not, and is
listed.

### How hunks are split

| Hunk | Result |
| --- | --- |
| Git joins the session's lines and another session's into one hunk (two entries added one below the other to a list) | Split between them; only the session's own lines are committed. |
| It mixes the session's lines with lines no session wrote | Left out and named, with the reason and the other sessions that wrote some of it. |
| One session's line there replaced another's | Left out and named, unless the journal's kept versions place every line (below). |
| Two sessions appended blocks at the same place, such as the end of a list, and each changed the line before its block (a comma after the last entry's `}`) | Each block is its writer's; a line both changed is left out for both and named as one that needs a decision. |
| The two sessions' lines there could be in more than one order (one session changed "A B C" to "B X" and the other removed B: X could go above B or below it) | Left out and named. |
| Another session changed the file in a write whose lines are not known | Committed, unless one of its lines appears in the file's changes since `HEAD` more often than the session wrote it, or the session's earlier write of that line may already have been committed through Git; that hunk is then named, with the reason. |
| A formatter reflowed lines only | Each line stays with the session that wrote it. |
| A formatter joined two sessions' lines into one | Its owner is not known, and the hunk is left out. |

Lines are matched by content, not position, so sessions editing one file in
turn keep their own hunks however their edits shift each other's lines.

Content alone cannot tell whose a common line is when both sessions wrote
one like it (`},`, `{`, a blank line). For a hunk that holds both sessions'
lines, `status --mine` and `commit --mine` then replay the file's journaled
versions from `HEAD`, in order, to place each line: a line is the session's
whose write put it there, and a line one session wrote and the other then
changed is both sessions'. Each run of one session's lines is split off as
its own, if the journal also credits one of that run's lines to that session
alone. A line both changed is left out for both (`unknown`, "this session
and another both changed these lines"), and the two decide which commits it;
once one has committed its own lines, the journal no longer credits it with
that line, so the other's next `commit --mine` takes it.

The lines are not placed, and the hunk is split by content as above, when
any version is no longer kept, a write's lines are not known, a write the
journal did not see changed the file, the file has more than 64 journaled
writes since `HEAD`, or a removed line is both sessions'.

| Outcome | Exit |
| --- | --- |
| Some hunks or files were left out; the session's others were committed (result `partial`) | 3 |
| Nothing else of its own to commit | 1 |
| The partial patch would not keep the session's lines in their one place among the other session's, or does not apply exactly to the version in the index | 1; nothing is committed. |

### Which session it commits for

| Run from | Session |
| --- | --- |
| An agent's shell (Claude Code `Bash`, Codex `Bash`) | The one running the command. |
| A terminal | Pass `--session`. A session's first briefing says "Your LangSpan session ID is …", and so does `status --mine`. |

It looks for the running command in its own state directory, so with hooks
installed under `--state-dir`, pass the same `--state-dir`. When it finds no
running session, the error names the directory it looked in and, if a
LangSpan hook installed in the checkout names another one, that one.

### Files a running subagent changed

A file that one of the session's subagents changed is left out whole while
that subagent runs, and the result names the subagent (`partial`, exit 3).
Wait until the subagent ends, then commit again. To take the file anyway, name
it: `langspan commit --mine -m "..." PATH`. The result then says whose lines
went along. A plain `git commit` is held once if it would take uncommitted
lines of a subagent known to run, and again only after the subagent writes.

| Subagent of | Once it has ended |
| --- | --- |
| Claude Code, Codex | The parent's next `commit --mine` takes its files. |
| Grok Build, Antigravity | It is a session of its own: take its work with `langspan commit --mine --adopt ID -m "..."`. |

### Files no session wrote

A file a command generated while another session's command ran (a script
writing golden files, a code generator) is no session's: two commands at once
cannot tell whose it is. It is left uncommitted, and the output says so. Name
it to commit it:

```sh
langspan commit --mine -m "Regenerate the golden stores" tests/golden/a.json tests/golden/b.json
```

With paths (relative to where you run it), only those files are committed,
and in them lines no session wrote are taken as this session's and listed as
taken (`claimed` in `--json`).

| Named file | Result |
| --- | --- |
| You and another session changed separate lines in a tracked file, and LangSpan can attribute each hunk | Each session can name the same path to commit its own hunks. |
| LangSpan cannot separate your change from another writer's | The refusal names the writer and the affected lines when known. LangSpan queues a notice for the writer's next briefing. If it cannot queue the notice, the refusal says why. |
| No uncommitted change, or outside the checkout | An error. |
| A path that begins with `-` | Put `--` before it. |

When writers share a refused hunk, coordinate with the other writer. If you
continue their work after their session ends, run `langspan adopt SESSION`
and retry the commit. This also applies when you omit the path.

### A commit that removes a peer's recent lines

A commit that would remove lines another live session added recently is held
once, and nothing is committed (exit 1, result `refused`, with `reverts` in
`--json`: each file, where in it, and the session that added the lines). That
covers a stale copy written back, a regenerated file that drops a line another
session added by hand, or a patch that carries the reverse of their commit.

The lines are the session's own journaled writes and its `commit --mine`
commits among `HEAD`'s last 64 moves (the branch's reflog names the session).
A blank line, or one of fewer than four characters, does not count.

Re-read the files: if the removal is meant, run the same command again and it
commits. If the coordinator cannot be reached, the commit goes ahead, and the
output says the check did not run (`reverts_unchecked`).

A journal entry a newer LangSpan wrote is skipped, so its lines count as no
session's. The output names each such file of the commit, or of any file when
none is named, with the session that wrote it (`unread` in `--json`: `path`
and `session_id`).

### MCP, the result and Git hooks

The MCP tool `langspan_commit_mine` does the same (with `paths`, relative to
the workspace root). Its result holds the same fields as `--json`, plus
`exit_code` and `request_id`:

| Field | Holds |
| --- | --- |
| `result` | The outcome, such as `partial` or `refused`. |
| `session_id` | The session committed for. |
| `commit` | The commit made. |
| `paths` | The files committed. |
| `claimed` | When a named file was taken. |
| `left` | What was left uncommitted. |
| `refused` | The hunks or files refused. |
| `reverts` | When the commit was held for removing a peer's lines. |
| `unread` | Skipped journal entries a newer LangSpan wrote, for the files concerned. |
| `moved` | Whether the branch moved. |
| `index` | When the shared index could not be updated. |

The output lists what was left uncommitted. When anything was left or
refused, it points to `langspan status --mine` for the lines still this
session's.

Each commit hook gets ten minutes and writes both output streams to stderr as
it runs. If `pre-commit`, `prepare-commit-msg` or `commit-msg` refuses,
LangSpan stops before creating the commit and names the hook. With Git before
2.36, hooks run from `core.hooksPath` or the Git directory's `hooks`.

If a hook times out, LangSpan stops its process group. Keep the hook to quick
checks and leave the slow ones to the landing gate, as shown for
[`LANGSPAN_COMMIT_GATE`](#commit-files-shared-with-live-sessions). If it loses the result
of a hook before the commit, it checks `HEAD` and stops. If Git loses the
result of the branch update, LangSpan checks whether the branch contains the
new commit. When it cannot establish the outcome, inspect `git reflog` before
running `commit --mine` again.

## See what commit --mine would take

To see first what `commit --mine` would take:

```sh
langspan status --mine [--session ID] [--root DIR] [--json]
```

```text
Uncommitted changes of this session (claude-code.…):
shared.txt  mixed  lines 10-14 mine, line 22 no session's, lines 40-41 claude-code.…
src/new.rs  mine   lines 1-30
3 changed file(s) hold other sessions' lines.
```

It lists, by path, each changed file that holds this session's lines, whether
some of it is `staged` in the shared index, and each hunk's first line, line
count and owner.

| File | Meaning |
| --- | --- |
| `mine` | `commit --mine` would commit all of it. |
| `mixed` | Only its hunks marked mine. |
| `unknown` | It would refuse, and why. |
| `whole` | Attributed as a whole (binary, over 512 KiB, a mode change), with no hunks. |

| Hunk owner | Meaning |
| --- | --- |
| `mine` | This session's. |
| `others` | Another session's, with `sessions`. |
| `none` | No session wrote it. |
| `unknown` | With `reason`. |

`others` counts the changed files that hold other sessions' lines, also where
they share an `unknown` hunk with this session's. At most 200 files are listed
(`truncated` when there are more).

It runs the same attribution as `commit --mine` and finds its session the same
way. It changes nothing: no private index, no commit, and Git reads run with
`--no-optional-locks`. The MCP tool `langspan_my_changes` does the same. Other
worktrees and machines are not included.

## Check only this session's lines

A check run in the shared checkout sees every session's unfinished edits.
`check --mine` runs a command against `HEAD` plus only this session's
uncommitted lines, the same lines `commit --mine` would commit, in a
temporary tree, and leaves this checkout untouched.

```sh
langspan check --mine [--session ID] [--root DIR] -- COMMAND...
```

The command's exit code is this command's. It sees `CARGO_TARGET_DIR` as
this process was given it. When that variable is unset, Cargo builds inside
the temporary tree, and that build is removed with the tree, so the next
run builds again. `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE`
are not passed on, so the command cannot use this checkout's index. The
temporary tree is removed when the command finishes, when it fails, when
this process is interrupted, and when it does not finish within 30 minutes
(that wait exits 1; an interrupt exits 130 for SIGINT and 143 for SIGTERM;
neither is the command's exit code). A patch that does not apply is
reported and the command is not run. Hunks `commit --mine` would refuse stay as they are in
`HEAD`. With nothing of this session's to take, the command runs against
`HEAD`.

## Ship your commits to a pull-request branch

Every session in a shared checkout commits to the one branch checked out
there. A team that merges through pull requests needs each task's commits on
a branch of its own. To put them there without a checkout:

```sh
langspan ship BRANCH COMMIT... [--remote NAME] [--root DIR] [--json]
langspan ship BRANCH COMMIT... --pr --title TEXT --body-file FILE [--base BRANCH] [--remote NAME] [--root DIR] [--json]
```

```text
Shipped 2 commit(s) to origin/feat/upload at 4f1c… (a new branch from origin/main). Your checkout was not changed. Open its pull request once with: gh pr create --head feat/upload
```

```mermaid
flowchart LR
    Commits["commit --mine commits,<br/>oldest first"] -->|"git merge-tree, in memory"| Onto["Remote BRANCH, or its<br/>default branch if new"]
    Onto -->|"applies cleanly"| Pushed["Pushed as a fast-forward"]
    Onto -->|"conflict"| Listed["Nothing pushed;<br/>paths listed, exit 1"]
```

*Figure 3. `ship` cherry-picks the named commits onto the remote branch in
memory and pushes a fast-forward, without touching the checkout.*

Name the commits `commit --mine` printed, oldest first. Each is cherry-picked
in memory (`git merge-tree`) onto the remote's `BRANCH`, or onto its default
branch when `BRANCH` does not exist yet, keeping its author and message; one
whose parent is already that tip is kept as it is, with its ID. The
result is pushed as a fast-forward, and the push is never forced. A commit
whose change the branch already has is left out, so shipping the same commits
again pushes nothing.

Nothing is checked out: your working tree, index, `HEAD`, branches and
remote-tracking branches stay as they were, and other sessions' uncommitted
work is not touched.

| Case | Result |
| --- | --- |
| The remote's default branch (use [`land`](checks-and-landing.md) for that), `HEAD`, a full ref or merge commits | Refused before anything is fetched. |
| A commit does not apply cleanly | Nothing is pushed and the conflicting paths are listed (exit 1). Edit those files in the checkout so your change fits, commit with `commit --mine` and ship that commit too. |
| The remote refuses the push (the branch moved since the fetch, or a hook or protection rule refused it) | The reason is what Git and the remote said; run ship again to build on the branch's new tip. |

### Bring a pull-request branch up to date

To bring a pull-request branch that is behind the default branch up to date,
the same way:

```sh
langspan ship BRANCH --sync [--remote NAME] [--root DIR] [--json]
```

It merges the remote's default branch into the remote's `BRANCH` in memory and
pushes the merge as a fast-forward, or says the branch already contains it. On
a conflict it pushes nothing and lists the paths; fix them in the checkout and
ship a commit instead.

On the integration branch `.langspan/land.json` names, after a pull
request squash-merged that branch into the default branch, it counts the merge
from the branch's commit that pull request carried, read from GitHub through `gh`, and says so.
Files the branch changed again since then don't conflict, and what it
removed stays removed. Without `gh`, or when that commit can't be found, it
merges as Git would.

With `--pr --title TEXT --body-file FILE`, `ship` also opens the GitHub pull
request for `BRANCH` through `gh` (or updates the title and body of an already
open one), targeting `--base` or the remote's default branch, prints the pull
request number and URL, and never merges. If the branch already exists on the
remote with those commits (`nothing_to_ship`), `--pr` still opens or updates
its pull request.

### JSON

| Field | Holds |
| --- | --- |
| `result` | `pushed`, `nothing_to_ship`, `conflict` or `refused`. |
| `branch` | The branch. |
| `commit`, `onto`, `new_branch`, `commits`, `paths`, `said` | As they apply. |
| `pr` | Present with `--pr` when the branch exists on the remote: `number`, `url` and `action` (`created` or `updated`). |

Naming the commits is required for now; a later version is to default to the
session's own `commit --mine` commits since its last ship.

## Keep the checkout current with the integration branch

When the integration branch moves (another session landed, or the default
branch was merged into it), bring the shared checkout's branch up to date without
disturbing the edits sessions have in progress:

```sh
langspan catch-up [--onto BRANCH] [--remote NAME] [--root DIR]
                  [--upstream-wins] [--timeout-s N] [--json]
```

In this run of langspan 0.16.0, a teammate had pushed a new file and a line
at the top of `notes.txt` to `main`, while session `claude-code.carol` had an
uncommitted line at the bottom of `notes.txt`:

```text
$ langspan catch-up
Moved main to d02e8246c5b623d84fd32092791180ca6ee40c19, which contains origin/main: 1 file(s) taken, 1 merged into uncommitted edits.
  merged into an edit: notes.txt
Told 1 session(s) editing those files: claude-code.carol.
```

`notes.txt` then held both lines, and carol's stayed uncommitted. When the
incoming change overlaps an edit, nothing moves (exit 1):

```text
main was not brought up to date with origin/main; nothing was written or moved, because of:
  notes.txt: the incoming change conflicts with an uncommitted edit
Run catch-up again once those are resolved.
Told 1 session(s) editing those files: claude-code.carol.
```

```mermaid
flowchart LR
    Fetch["Fetch the remote's BRANCH"] -->|"merge in memory"| Files["Each changed file"]
    Files -->|"nobody edited it"| Take["Takes the new version"]
    Files -->|"uncommitted edit"| Merge["Incoming change merged<br/>into the working copy"]
    Take -->|"index takes those files only"| Move["Branch moves"]
    Merge -->|"edit stays uncommitted"| Move
    Move -->|"message from LangSpan"| Told["Sessions whose edits<br/>were merged into"]
```

*Figure 4. `catch-up` merges in memory, then handles each changed file on its
own, so uncommitted edits stay in place while the branch moves.*

It fetches the remote's `BRANCH` (by default the branch the checkout is on)
and makes the merge in memory. Each file the merge changes is then handled on
its own: a file nobody edited takes the new version, and a file with an
uncommitted edit gets the incoming change merged into its working copy, the
edit staying uncommitted. The branch moves (a fast-forward when it has no
commits of its own, otherwise a merge commit), and the index takes the new
versions of those files only.

A whole-tree `git merge` would refuse while any session edits a file the
integration branch changed, and a reset would drop the edit.

### When nothing moves

Any of these changes nothing at all and is listed (exit 1):

- the branch's own commits conflict with the incoming ones (without
  `--upstream-wins`, below);
- the incoming change conflicts with an uncommitted edit, deletes an edited
  file or changes a deleted one;
- it adds a file that is untracked here with other content;
- a file has a staged change;
- a path is a symbolic link, a submodule or under a symbolic link.

A file or the branch that changes while it runs also stops it before it moves
the branch; run it again.

The sessions whose edits were merged into, or whose edits hold the round back,
get a message from LangSpan through the coordinator, naming the files and
what to do. They are found from the
[line journal](../adr/0026-commit-guard-and-commit-mine.md).

One round may take `--timeout-s` seconds in all, the fetch included (default
600, at most 3600). A large repository on a busy disk can take minutes to fetch
and merge; a round that runs out of time changes nothing.

### Settle a conflict with the branch's own commits

In a checkout many agents share, nobody may run `git merge`, so a round
that waits on the branch's own commits would wait for ever. With
`--upstream-wins`, where the branch's own commits conflict with the incoming
ones, in content or as a change against a deletion, the incoming side wins.
Use it when those commits reach the integration branch through
`langspan land`, which carries them as they landed. A conflict of another
kind, such as a rename against a rename, still waits.

A conflict with an uncommitted edit always waits, and the session is told.
Keeping either side's whole hunk would undo the other side's lines in the
working tree while the branch holds them, and the checkout would no longer
build.

### JSON

| Field | Holds |
| --- | --- |
| `result` | `up_to_date`, `moved`, `waiting` or `raced`. |
| `branch`, `upstream` | The branches. |
| `commit`, `taken`, `merged` | As they apply. |
| `left` | Each a `path` and a `why`. |
| `told`, `not_told` | The sessions messaged, and those not. |

Files are written as Git stores them, so a checkout whose filters or
line-ending conversion rewrite files on checkout is not supported yet.

## Take over an ended session's uncommitted work

A session that ends before it commits (its process crashed or was killed, the
disk filled) leaves its edits in the checkout, credited to it. A session that
carries on the same task takes them over:

```sh
langspan adopt SESSION [--session ID] [--root DIR] [--request-id ID] [--json]
```

```text
Session claude-code.… adopted the uncommitted work of ended session claude-code.…. Reason: both sessions have the same task line. Its lines in 2 file(s) are now this session's: a.txt, b.txt. …
```

```mermaid
flowchart LR
    Adopt["langspan adopt SESSION"] -->|"ended, same workspace?"| Coord["Coordinator"]
    Coord -->|"yes"| Event["session_adopted event"]
    Event -->|"journal entries credited,<br/>age kept"| Mine["status --mine and<br/>commit --mine treat them as own"]
    Coord -->|"no"| Refused["Refused; nothing changes"]
```

*Figure 5. The coordinator checks that the session has ended, records the
transfer, and the ended session's journal entries are credited to the
adopter.*

The coordinator checks that `SESSION` has ended (the host reported its end, or
its process is known to have exited) and worked in the same workspace. It
records the transfer as a `session_adopted` event naming both sessions. Then
the journal entries of `SESSION` and its ended subagents are credited to the
adopting session, keeping their age, so `status --mine` and `commit --mine`
treat those lines as its own.

Ending a session does not end its subagents: a subagent that has not ended
keeps its lines, and the report names it (`live` in `--json`). Lines another
session also wrote stay shared, exactly as before, and other sessions' lines
stay theirs.

### When adoption is refused

The adoption is refused, and nothing changes, in these cases:

| Error | Cause |
| --- | --- |
| `session_ended` | The adopting session has ended (the host reported its end, or its process exited). The refusal names that session ID and the `langspan session start` command to register again. |
| `session_live` | The session has not ended. Each adoption checks the process LangSpan watches for that session first, so an adoption made right after that process exits holds. The refusal names the process when it was still running. A killed session whose process LangSpan never observed counts as live. |
| `other_workspace` | It worked in another workspace. |
| `already_adopted` | Another session already adopted it. |

Running it again is safe: the coordinator answers `already_adopted` with
nothing new recorded, and any lines still credited to the ended session are
credited then. A retry with the same `--request-id` is checked again too: if
the ended session has resumed since, the retry is refused with `session_live`
and credits none of its lines.

### Chains of adoption

An adopter that ends after its adoption is recorded, but before its lines are
credited, leaves them under the session it adopted. Adopting that adopter
credits them as well: the coordinator names every session whose adoptions lead
to it (`earlier` in the coordinator's answer), and their lines move with its
own. The exceptions are subagents that have not ended and sessions that have
resumed since they were adopted. A subagent that another session adopted keeps
its lines for that session, even before that session's adoption credits them
(`kept` in the coordinator's answer).

The reason shown is a message the ended session sent the adopter (addressed to
it, or a handoff it took) or a `Task:` line both share. Neither is required, so
the person or agent decides.

The adopting session is found as for `commit
--mine`. The MCP tool `langspan_adopt` does the same. `status` and the
dashboard name the transfer.

### Adopt and commit in one step

`commit --mine` can adopt first, so the continuing session commits the ended
session's lines in one step (issue #729):

```sh
langspan commit --mine -m MESSAGE --adopt SESSION   # as langspan adopt SESSION, then the commit
langspan commit --mine -m MESSAGE --same-task       # every ended session of this session's task
```

With `--same-task`, each session whose journaled lines are still uncommitted
in the checkout is asked of the coordinator as an adoption that holds only
when both sessions have the same `Task:` line. It is refused, and its lines
stay where they are, for another task (`different_task`), for a session that
has not ended (`session_live`), and for one another session adopted. The
commit's report starts with each adoption made (`adopted` in `--json`).

### Commit files shared with live sessions

When your lines and a live session's are interleaved in the files you need,
and a commit of only yours would not work, commit the files whole:

```sh
langspan commit --shared -m MESSAGE [--wait-s SECONDS] PATH...
```

It takes only the files you name, as they are on disk, with every session's
uncommitted lines in them. Its report names each other session whose lines
it took, with the files and lines, and the commit message gets a
`LangSpan-Co-author: SESSION` trailer for each. Those sessions are told their
lines are committed, so they don't commit them again.

It is refused (result `held`, exit 1) while another session is writing a
named file, so a half-finished edit is never taken; `--wait-s` waits for
the write to end. When the repository declares a gate in
`.langspan/land.json`, the gate runs on exactly the commit before the branch
moves, with the policy read from `HEAD`; if it fails or runs out of time,
nothing is committed (result `gate_failed`, exit 1), and the report gives
the log. Without a declared gate only the repository's commit hooks run.

The gate runs in a temporary checkout of the commit. `LANGSPAN_GATE_CHECKOUT`
names your checkout, so a gate script can copy a build or import cache from
it (copy, don't share it). The repository's commit hooks still run first, on
the same tree; when a gate is declared they get
`LANGSPAN_COMMIT_GATE=declared`, so a hook can skip the checks the gate runs
again. Skip only those: keep every check the gate doesn't run, above all a
privacy or secrets check, on every commit.

```sh
./scripts/quick-checks.sh            # lint, formatting, secrets: always
if [ "$LANGSPAN_COMMIT_GATE" != declared ]; then
  ./scripts/full-tests.sh            # the gate runs these on this commit
fi
```

A later `commit --mine` by a co-author that changes the lines it took is an
ordinary change to the committed text: the shared commit's reflog names it
as `langspan commit --shared SESSION`, so the revert hold doesn't read its
lines as the committing session's.

### Hand off what is left

A worker's last commit can tell its lead what it left in the same step:

```sh
langspan commit --mine -m MESSAGE --handoff LEAD_SESSION [--report PATH]
```

After the commit, LEAD_SESSION gets one message. It names the commit, the
number of files where this session's lines are still uncommitted (up to 8 of
them as the message's paths), the `langspan adopt -- SESSION` command to take
them over once this session ends, and the report path when given. The line
`Handed off to LEAD_SESSION.` follows the commit report (`handoff` in
`--json`); when the message can't be sent, the line says why and the commit
stands. When the commit took nothing, the message gives the reason and the
`langspan commit --shared` command that commits the files instead. A message holds at most 400 bytes, so a long `--report` path is
refused.

### The start briefing names ended work

When a session starts in a checkout where an ended session's journaled lines
are still uncommitted and nobody adopted them, its briefing says so once, with
that session's task line, and suggests the command:

```text
Session claude-code.… ended and left uncommitted work in this checkout (its task: "Fix the upload handler"). If you are continuing that task, run `langspan adopt -- claude-code.…` to take its lines over as yours; otherwise leave them.
```

At most four such sessions are named, and at most 32 files are compared with
`HEAD` to find them, within half the start hook's time.

## Formatters keep who wrote a line

A formatter or other workspace-wide command (`cargo fmt --all`) does not
change who wrote a line it only reformats. Where the command kept a line's
tokens in order and changed only whitespace and line breaks (re-indented,
re-wrapped, joined or split it), each line it left keeps the author of the
uncommitted lines it came from. That author is the session that ran the
formatter, another session, or both sessions' own lines in one file.

This holds whoever ran the command and whether or not another session's
command ran at the same time. So `cargo fmt --all` during another session's
test run leaves each session's `commit --mine` able to take its own hunks, and
a new file one session wrote stays that session's after another session's
formatter rewrites it.

### How tokens are compared

| Files | Compared as |
| --- | --- |
| Rust, TypeScript and JavaScript | Words and punctuation, each string or character literal one token whitespace and all, with a comma just before a closing `)`, `]` or `}` ignored (a formatter adds and drops those when it wraps a list). |
| Markdown | Words and punctuation. |
| Python | Words, punctuation and strings, with the indentation of each line that starts a statement as content, so re-wrapping a call inside its parentheses is formatting but re-indenting a block is not. |
| YAML, Makefiles and other indentation-sensitive files (`.haml`, `.pug`, `.sass`, `.styl`, `.nim`, `.fs` and the others ADR 0011 lists) | Words and punctuation, with every line's indentation as content. |
| Any other file | Its text with all whitespace removed. |

Trailing whitespace and blank lines are always formatting.

### Changes that alter tokens

A change that alters tokens (a rename, an added line) is credited as before:
to the command's session when nothing else could have made it and it rewrote
no other session's uncommitted line, and otherwise to no session, so `commit
--mine` leaves or refuses it. The same holds for a file another session edited
through its edit tool while the command ran
([ADR 0011](../adr/0011-shell-writes.md)).

A line two sessions both wrote (a blank line, a closing brace) goes with the
lines around it in a hunk, so it does not stop either session's `commit
--mine` ([ADR 0026](../adr/0026-commit-guard-and-commit-mine.md)). So is a line
a formatter joins from one session's line and another's: the first of the two
to commit takes it with its own lines, and the other's commit takes the rest.

### Commands held before a rewrite

A reformat that changes tokens still leaves lines nobody's. So before such a
command runs, the Bash pre-tool hook holds it, once, when other live sessions
have uncommitted changes in files it may rewrite. The hold is a `deny` with
coverage `denied_rewrite`, on every host. Its text is "LangSpan held this
command: scope it to the files you changed, or coordinate with the other
session (langspan_send_message).", then each session and at most eight of its
files, then how many more, then how to scope the command to your own files.

| Command | Held |
| --- | --- |
| `cargo fmt` in any form | Yes: it formats every file of the workspace, even when files follow `--`. |
| `rustfmt FILE...` | Yes, for those files and the modules they declare. |
| `prettier --write PATH...`, directly or through `npx`, `pnpm exec` or `yarn` | Yes. |
| `cargo test` or `cargo nextest run` with `LANGSPAN_UPDATE_GOLDEN` set and no test filter, `-E` or `--test` | Yes: a golden update can rewrite any file. |
| A check such as `cargo fmt --check` or `prettier --check .` | No. |
| A golden update scoped to named tests | No. |

The same files do not hold a command again, whichever formatter runs, so
running the same command again runs it; a new file holds it once more. The
hook's log line says why nothing was held (`rewrite hold: …`).

In a shared checkout, format only the files you changed, by name: `rustfmt
FILE...` or `prettier --write FILE...`. Update only the golden files of your
own tests (`LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run -E 'test(NAME)'`). The
LangSpan skill says so too.

## When a Git step fails

When a Git step fails, the error names the step, its exit status and what Git
said (its last lines, at most 1 KiB, redacted as other relayed text is). The
commit guard's own Git reads report a failure the same way, in the hook's log
line, and give no decision.

The commit is built in the Git directory, so it needs to write there. Inside
an agent's workspace sandbox that directory is often read-only, and the error
then says so. Run `commit --mine` outside the sandbox (from a terminal, or with
the host's permission to run it unsandboxed), or make the Git directory
writable.

## Where the line record is kept

Which lines are whose comes from a journal the hooks keep on this machine
(`STATE/journal/`, owner-only). For each reported edit and observed shell
change, it holds the keys of the lines it added and removed, and a copy of
file versions up to 512 KiB. Nothing of it leaves the machine.

See [ADR 0026](../adr/0026-commit-guard-and-commit-mine.md) for the rules and
what is not covered (identical lines, moved lines, changes LangSpan did not
see).

## Hold a commit made outside an agent shell

The guard above reads only an agent's shell commands. A commit from your
terminal, an IDE or a script can still take a live session's uncommitted
lines. `langspan git-hook install` adds a Git `pre-commit` hook that closes
that gap. It is not installed unless you ask.

```sh
langspan git-hook install            # prints the hook; writes nothing
langspan git-hook install --apply    # writes it (follows core.hooksPath)
langspan git-hook remove --apply     # removes it
```

If a `pre-commit` hook that LangSpan did not write is already there, install
leaves it alone and names it. Call `langspan --state-dir DIR git-hook run
pre-commit` from it and treat exit code 10 as "hold the commit".

```mermaid
flowchart LR
    Commit["git commit from a terminal,<br/>IDE or script"] -->|"pre-commit hook"| Check["git-hook run pre-commit"]
    Check -->|"staged lines a live<br/>session wrote"| Fail["Commit fails once"]
    Fail -->|"same commit again"| Ok["Succeeds"]
    Check -->|"no coordinator, no journal<br/>or over 2 seconds"| Through["Goes through, one line printed"]
```

*Figure 6. The Git `pre-commit` hook fails a commit once when its staged
changes include a live session's lines; the same commit run again succeeds.*

When the staged changes include lines a live session wrote, the commit fails
once. The message (at most 1,200 bytes) names the sessions, files and lines,
and offers `git restore --staged PATH` or `langspan commit --mine --session
ID`. The same commit run again succeeds.

The hook never unstages, stashes or rewrites anything. `langspan commit
--mine` passes through it, and a commit an agent runs in its shell is left to
that shell's own guard.

If the coordinator is not running, the journal cannot be read or the check
takes more than 2 seconds, the commit goes through and the hook prints one
line saying the check did not run.

## Check that it worked

Run `langspan status --mine` in an agent's shell. It lists the session's files
as `mine`, `mixed` or `unknown`; then `langspan commit --mine -m MESSAGE`
commits those and prints the commit it made.

## Next steps

- [Checks and landing](checks-and-landing.md)
- [Collisions to reconcile](collisions.md)
- [Source versions](source-versions.md)
