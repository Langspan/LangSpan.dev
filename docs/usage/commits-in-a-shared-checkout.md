# Commits in a shared checkout

When several sessions work in one checkout they share one Git index, and a
commit takes whole files. The shell pre-tool hook (Claude Code and Codex
`Bash`, Cursor `Shell`) holds a command that
would stage or commit another live session's uncommitted changes: `git add -A`, `git add .`,
`git add -u`, `git add PATH…`, `git commit -a`, `git commit PATH…`, or a plain
`git commit` while the index already holds such changes. The reason names the
other session and its files and lines, and gives the options. The same command
run again is not held: each is held once, so the choice stays with the agent
and the owner. Changes no session made (your own editor), this session's own
changes, and changes of sessions that have ended never hold a commit. The
hold has the same text and coverage, `denied_commit`, on every host. The
guard reads the line journal only for the files the command would take, so
its time grows with those files, not with the journal. With the coordinator
down, a Git listing over its bounds (16 MiB of diff, 1,024 untracked files)
or the hook deadline reached, it makes no decision, and the hook's detail
says which.

To commit only what this session wrote:

```sh
langspan commit --mine -m "Fix the parser" [--session ID] [--root DIR] [--json]
```

Files whose every change is the session's are committed whole; in a file
that also holds another session's changes, only its own hunks. The commit is
built in a private index from `HEAD`, so nothing anyone else staged rides
along, and made with your identity and Git hooks. The branch moves only if no
other commit landed meanwhile; if one did, the session's changes are planned
again on top of it once, or the command refuses and nothing is lost. Everything else stays as it
was, staged or not, and is listed. When Git joins the session's lines and
another session's into one hunk (two entries added one below the other to a
list), the hunk is split between them and only the session's own lines are
committed. If a hunk mixes the session's lines with lines no session wrote,
or one session's line there replaced another's, or the two sessions' lines
there could be in more than one order (one session changed "A B C" to "B X"
and the other removed B: X could go above B or below it), that hunk is left
out and named, with the reason and the other sessions that wrote some of it.
The session's other hunks and files are still committed (result `partial`,
exit 3); with nothing else of its own, nothing is committed (exit 1). Nothing is
committed either if the partial patch would not keep the session's lines in
their one place among the other session's, or does not apply exactly to the
version in the index. Lines are matched by content, not position, so sessions
editing one file in turn keep their own hunks however their edits shift each
other's lines. When another session changed the file in a write whose lines
are not known, the session's hunks are still committed unless one of their
lines appears in the file's changes since `HEAD` more often than the session
wrote it, or the session's earlier write of that line may already have been
committed through Git; that hunk is then named, with the reason. A
formatter that only reflows lines keeps each line with the session that wrote
it; one that joins two sessions' lines into one makes a hunk whose owner is
not known, and that hunk is left out. Run from an agent's shell (Claude Code
`Bash`, Codex `Bash`, Cursor `Shell`), the
session is the one running the command; from a terminal, pass `--session` (a
session's first briefing says "Your LangSpan session ID is …", and so
does `status --mine`). It looks for the running command in its own state directory, so
with hooks installed under `--state-dir`, pass the same `--state-dir`; when
it finds no running session, the error names the directory it looked in and,
if a LangSpan hook installed in the checkout names another one, that one.
A file a command generated while another session's command ran (a script
writing golden files, a code generator) is no session's: two commands at once
cannot tell whose it is. It is left uncommitted, and the output says so. Name it
to commit it:

```sh
langspan commit --mine -m "Regenerate the golden stores" tests/golden/a.json tests/golden/b.json
```

With paths (relative to where you run it), only those files are committed,
and in them lines no session wrote are taken as this session's and listed as
taken (`claimed` in `--json`). A named file in which another session has
uncommitted changes is refused instead, naming that session, so naming a file
never takes another session's lines. A named file with no uncommitted change,
or outside the checkout, is an error. Put `--` before a path that begins with
`-`.

A commit that would remove lines another live session added recently is held
once, and nothing is committed (exit 1, result `refused`, with `reverts` in
`--json`: each file, where in it, and the session that added the lines). That
covers a stale copy written back, a regenerated file that drops a line
another session added by hand, or a patch that carries the reverse of their
commit. The lines are the session's own journaled writes and its
`commit --mine` commits among `HEAD`'s last 64 moves (the branch's reflog
names the session). A blank line, or one of fewer than four characters, does
not count. Re-read the files: if the removal is meant, run the same command
again and it commits. If the coordinator cannot be reached, the commit goes
ahead, and the output says the check did not run (`reverts_unchecked`).

The MCP tool `langspan_commit_mine` does the same (with `paths`, relative to
the workspace root), and its result holds the
same fields as `--json` (`result`, `session_id`, `commit`, `paths`, `claimed`
when a named file was taken, `left`, `refused`, `reverts` when the commit was
held for removing a peer's lines, `moved`, and `index` when the
shared index could not be updated),
plus `exit_code` and `request_id`. The output lists what was left
uncommitted and, when anything was left or refused, points to
`langspan status --mine` for the lines still this session's. If one of your
`pre-commit`, `prepare-commit-msg` or `commit-msg` hooks fails, nothing is
committed and the error names that hook. With Git before 2.36, which has no
`git hook run`, the hooks run from `core.hooksPath` or the Git directory's
`hooks`.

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

It lists, by path, each changed file that holds this session's lines:
`mine` (`commit --mine` would commit all of it), `mixed` (only its hunks
marked mine) or `unknown` (it would refuse, and why), whether some of it is
`staged` in the shared index, and each hunk's first line, line count and
owner: `mine`, another session's (`others`, with `sessions`), `none` (no
session wrote it) or `unknown` (with `reason`). A file attributed as a whole
(binary, over 512 KiB, a mode change) is `whole`, with no hunks. `others`
counts the changed files that hold other sessions' lines, also where they
share an `unknown` hunk with this session's. At most 200 files
are listed (`truncated` when there are more). It runs the same attribution as
`commit --mine`, finds its session the same way, and changes nothing: no
private index, no commit, and Git reads run with `--no-optional-locks`. The
MCP tool `langspan_my_changes` does the same. Other worktrees and machines
are not included.

## Ship your commits to a pull-request branch

Every session in a shared checkout commits to the one branch checked out
there. A team that merges through pull requests needs each task's commits on
a branch of its own. To put them there without a checkout:

```sh
langspan ship BRANCH COMMIT... [--remote NAME] [--root DIR] [--json]
```

```text
Shipped 2 commit(s) to origin/feat/upload at 4f1c… (a new branch from origin/main). Your checkout was not changed. Open its pull request once with: gh pr create --head feat/upload
```

Name the commits `commit --mine` printed, oldest first. Each is
cherry-picked in memory (`git merge-tree`) onto the remote's `BRANCH`, or
onto its default branch when `BRANCH` does not exist yet, keeping its author
and message, and the result is pushed as a fast-forward. A commit whose
change the branch already has is left out, so shipping the same commits again
pushes nothing. Nothing is checked out: your working tree, index, `HEAD`,
branches and remote-tracking branches stay as they were, and other sessions'
uncommitted work is not touched. The push is never forced. Ship refuses the
remote's default branch (use [`land`](checks-and-landing.md) for that),
`HEAD`, a full ref and merge commits, before anything is fetched.

When a commit does not apply cleanly, nothing is pushed and the conflicting
paths are listed (exit 1). Edit those files in the checkout so your change
fits, commit with `commit --mine` and ship that commit too. When the remote
refuses the push (the branch moved since the fetch, or a hook or protection
rule refused it), the reason is what Git and the remote said; run ship again
to build on the branch's new tip.

To bring a pull-request branch that is behind the default branch up to date,
the same way:

```sh
langspan ship BRANCH --sync [--remote NAME] [--root DIR] [--json]
```

It merges the remote's default branch into the remote's `BRANCH` in memory
and pushes the merge as a fast-forward, or says the branch already contains
it. On a conflict it pushes nothing and lists the paths; fix them in the
checkout and ship a commit instead.

`--json` gives `result` (`pushed`, `nothing_to_ship`, `conflict` or
`refused`), `branch`, and as they apply `commit`, `onto`, `new_branch`,
`commits`, `paths` and `said`. Naming the commits is required for now; a
later version is to default to the session's own `commit --mine` commits
since its last ship.

## Keep the checkout current with the integration branch

When the integration branch moves (another session landed, or a promotion
was merged back), bring the shared checkout's branch up to date without
disturbing the edits sessions have in progress:

```sh
langspan catch-up [--onto BRANCH] [--remote NAME] [--root DIR] [--json]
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

It fetches the remote's `BRANCH` (by default the branch the checkout is on)
and makes the merge in memory. Each file the merge changes is then handled
on its own: a file nobody edited takes the new version, and a file with an
uncommitted edit gets the incoming change merged into its working copy, the
edit staying uncommitted. The branch moves (a fast-forward when it has no
commits of its own, otherwise a merge commit), and the index takes the new
versions of those files only. A whole-tree `git merge` would refuse while
any session edits a file the integration branch changed, and a reset would
drop the edit.

Any of these changes nothing at all and is listed (exit 1): the branch's own
commits conflict with the incoming ones, the incoming change conflicts with
an uncommitted edit, deletes an edited file or changes a deleted one, adds a
file that is untracked here with other content, a file has a staged change,
or a path is a symbolic link, a submodule or under a symbolic link. A file
or the branch that changes while it runs also stops it before it moves the
branch; run it again.

The sessions whose edits were merged into, or whose edits hold the round
back, get a message from the owner through the coordinator, naming the files
and what to do. They are found from the [line journal](../adr/0026-commit-guard-and-commit-mine.md).

`--json` gives `result` (`up_to_date`, `moved`, `waiting` or `raced`),
`branch`, `upstream`, and as they apply `commit`, `taken`, `merged`, `left`
(each a `path` and a `why`), `told` and `not_told`. Files are written as Git
stores them, so a checkout whose filters or line-ending conversion rewrite
files on checkout is not supported yet.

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

The coordinator checks that `SESSION` has ended (the host reported its end,
or its process is known to have exited) and worked in the same workspace,
and records the transfer as a `session_adopted` event naming both sessions.
Then the journal entries of `SESSION` and its ended subagents are credited
to the adopting session, keeping their age, so `status --mine` and
`commit --mine` treat those lines as its own. Ending a session does not end
its subagents: a subagent that has not ended keeps its lines, and the report
names it (`live` in `--json`). Lines another session also wrote stay shared,
exactly as before, and other sessions' lines stay theirs.

The adoption is refused, and nothing changes, for a session that has not
ended (`session_live`: a killed session whose process LangSpan never observed
counts as live), for one of another workspace (`other_workspace`), and for one
another session already adopted (`already_adopted`). Running it again is safe:
the coordinator answers `already_adopted` with nothing new recorded, and any
lines still credited to the ended session are credited then. A retry with the
same `--request-id` is checked again too: if the ended session has resumed
since, the retry is refused with `session_live` and credits none of its lines.
An adopter that ends after its adoption is recorded, but before its lines are
credited, leaves them under the session it adopted. Adopting that adopter
credits them as well: the coordinator names every session whose adoptions
lead to it (`earlier` in the coordinator's answer), and their lines move with
its own, except those of subagents that have not ended and of sessions that
have resumed since they were adopted. A subagent that another session adopted
keeps its lines for that session, even before that session's adoption credits
them (`kept` in the coordinator's answer). The reason shown
is a message the ended session sent the adopter (addressed to it, or a
handoff it took) or a `Task:` line both share; neither is required, so the
person or agent decides. The adopting session is found as for
`commit --mine`. The MCP tool `langspan_adopt` does the same. `recap` names
the transfer under both sessions, as do `status` and the dashboard.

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

When a session starts in a checkout where an ended session's journaled lines
are still uncommitted and nobody adopted them, its briefing says so once,
with that session's task line, and suggests the command:

```text
Session claude-code.… ended and left uncommitted work in this checkout (its task: "Fix the upload handler"). If you are continuing that task, run `langspan adopt -- claude-code.…` to take its lines over as yours; otherwise leave them.
```

At most four such sessions are named, and at most 32 files are compared with
`HEAD` to find them, within half the start hook's time.

A formatter or other workspace-wide command (`cargo fmt --all`) does not
change who wrote a line it only reformats. Where the command kept a line's
tokens in order and changed only whitespace and line breaks (re-indented,
re-wrapped, joined or split it), each line it left keeps the author of the
uncommitted lines it came from: the session that ran the formatter, another
session, or both sessions' own lines in one file. This holds whoever ran the
command and whether or not another session's command ran at the same time,
so `cargo fmt --all` during another session's test run leaves each session's
`commit --mine` able to take its own hunks, and a new file one session wrote
stays that session's after another session's formatter rewrites it. Tokens
are compared by language: Rust, TypeScript and JavaScript as words and
punctuation, each string or character literal one token whitespace and all,
with a comma just before a closing `)`, `]` or `}` ignored (a formatter adds
and drops those when it wraps a list); Markdown as words and punctuation;
Python as words, punctuation and strings, with the indentation of each line
that starts a statement as content, so re-wrapping a call inside its
parentheses is formatting but re-indenting a block is not; YAML, Makefiles
and other indentation-sensitive files (`.haml`, `.pug`, `.sass`, `.styl`,
`.nim`, `.fs` and the others ADR 0011 lists) as words and punctuation with
every line's indentation as content; any other file as its text with all
whitespace removed. Trailing whitespace and blank lines are always
formatting.

A change that alters tokens (a rename, an added line) is credited as before:
to the command's session when nothing else could have made it and it
rewrote no other session's uncommitted line, and otherwise to no session, so
`commit --mine` leaves or refuses it. The same holds for a file another
session edited through its edit tool while the command ran
([ADR 0011](../adr/0011-shell-writes.md)). A line two sessions both wrote (a
blank line, a closing brace) goes with the lines around it in a hunk, so it
does not stop either session's `commit --mine`
([ADR 0026](../adr/0026-commit-guard-and-commit-mine.md)). So is a line a
formatter joins from one session's line and another's: the first of the two
to commit takes it with its own lines, and the other's commit takes the rest.

A reformat that changes tokens still leaves lines nobody's. So before such a
command runs, the Bash pre-tool
hook holds it, once, when other live sessions have uncommitted changes in
files it may rewrite: "LangSpan held this command: it may rewrite files that
another live session in this checkout has not committed.", then each session
and at most eight of its files, then how many more, then how to scope the
command to your own files. The hold is a `deny` with coverage
`denied_rewrite`, on every host. The hook recognizes `cargo fmt` in any form
(it formats every file of the workspace, even when files follow `--`),
`rustfmt FILE...` (those files and the modules they declare), `prettier
--write PATH...` (directly or through `npx`, `pnpm exec` or `yarn`), and
`cargo test` or `cargo nextest run` with `LANGSPAN_UPDATE_GOLDEN` set and no
test filter, `-E` or `--test` (a golden update can rewrite any file). A check
such as `cargo fmt --check` or `prettier --check .`, or a golden update scoped
to named tests, holds nothing. The same files do not hold a command again,
whichever formatter runs, so running the same command again runs it; a new
file holds it once more. The hook's log line says why nothing was held
(`rewrite hold: …`). In a shared checkout, format only the files you changed,
by name: `rustfmt FILE...` or `prettier --write FILE...`, and update only the
golden files of your own tests (`LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run -E
'test(NAME)'`). The LangSpan skill says so too.

When a Git step fails, the error names the step, its exit status and what Git
said (its last lines, at most 1 KiB, redacted as other relayed text is). The
commit is built in the Git directory, so it needs to write there: inside an
agent's workspace sandbox that directory is often read-only, and the error then
says so. Run `commit --mine` outside the sandbox (from a terminal, or with the
host's permission to run it unsandboxed), or make the Git directory writable.
The commit guard's own Git reads report a failure the same way, in the hook's
log line, and give no decision.

Which lines are whose comes from a journal the hooks keep on this machine
(`STATE/journal/`, owner-only): for each reported edit and observed shell
change, the keys of the lines it added and removed, and a copy of file
versions up to 512 KiB. Nothing of it leaves the machine. See
[ADR 0026](../adr/0026-commit-guard-and-commit-mine.md) for the rules and what
is not covered (identical lines, moved lines, changes LangSpan did not see).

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

When the staged changes include lines a live session wrote, the commit fails
once. The message (at most 1,200 bytes) names the sessions, files and lines,
and offers `git restore --staged PATH` or `langspan commit --mine --session
ID`. The same commit run again succeeds. The hook never unstages, stashes or
rewrites anything. `langspan commit --mine` passes through it, and a commit
an agent runs in its shell is left to that shell's own guard.

If the coordinator is not running, the journal cannot be read or the check
takes more than 2 seconds, the commit goes through and the hook prints one
line saying the check did not run.
