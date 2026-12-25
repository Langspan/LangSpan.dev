# ADR 0011: Shell writes

**Status:** Implementation decision for the owner-directed coordination work,
24 November 2026. Extends [ADR 0002](0002-claude-code-adapter.md),
[ADR 0003](0003-native-coordination-observation.md) and
[ADR 0005](0005-source-versions-and-stale-writes.md). Tested with the real daemon,
Git and hook executable (`tests/hosts/shell_writes.rs`); not yet observed with a
real Claude Code or Codex session.

## Context

Agents change files through shell commands as often as through edit tools:
`sed -i`, `cat > file`, `mv`, formatters, code generators. Until now such a
change bypassed LangSpan. Only the Git observer saw it, unattributed, and the
session that made it was refused once on its next reported edit of the file,
because its known version was out of date.

A shell command's write set cannot be known before it runs. A script, a
formatter or a loop can write anything. Claiming to gate shell writes in
general would be false.

## Decision

Two layers, each with a stated reach.

**1. Before the command: admission, only when the write set is certain.** The
command is parsed by a small, conservative grammar
([`src/shell.rs`](../../src/shell.rs)). Only when the whole command is a
simple command, or a chain joined by `;`, `&&` or `|`, of these forms:

| Form | Writes |
| --- | --- |
| `> path`, `>> path`, `2> path` on any allowed command | `path` (`/dev/null` ignored) |
| `tee [-a] path…` | each `path` |
| `sed -i[SUFFIX] script path…` (also `-i ''`, `--in-place`, `-e`) | each `path`, and `path` + suffix |
| `mv a b` | `a` and `b` |
| `cp a b` | `b` |
| `rm [-f] path…`, `touch path…`, `truncate -s N path…` | each `path` |
| `echo`, `printf`, `cat`, `true`, and `sed` without `-i` | nothing |
| `cat > path <<'EOF'` or `cat <<'EOF' > path`, alone, with one heredoc (see "A heredoc that rewrites a file" below) | `path` |
| `NAME=value` alone, then `$NAME`, `${NAME}` or `"$NAME"` as a whole word later in the line (see "A variable given a literal path" below) | as if `value` were written there |

and every target is a literal path that resolves to a file inside the
workspace, are the targets admitted as one edit. A current holder of any of
them makes the hook answer `deny`; a stale known version gives the once-only
stale refusal of ADR 0005.

Anything else gets no decision: any other variable, globs, `$(…)`, backticks,
backslashes, `~`, braces, subshells, `||`, `&`, `<`, any other heredoc (the
parse stops at `<<`, so a body is never read as shell), comments, more than one line,
any other assignment, `cd`, `eval`, `xargs`, any loop but a `for` over literal words (see "A `for` loop over literal words" below), any other command (including
`python3 fix.py` or `./x.sh`, whose targets are unknown), unsupported options,
a `sed` script with any command other than `s`, `y`, `d` and `p` or an `s`
flag of `w` or `e`, `-f` script files, `..`, a target outside the workspace
or a directory, more than 64 targets, a command over 8 KiB. A parse failure
never denies.

Nothing is denied either when the workspace snapshot (below) is incomplete,
or while a merge, rebase, cherry-pick or revert is under way or a file is
conflicted.

**2. After the command: observation, whenever the comparison is exact.** The
pre-tool hook records a snapshot of the workspace, keyed by the tool call, in
an owner-only file under `STATE/shell/`. The post-tool hook takes another and
compares them.

- A snapshot is `git status --porcelain=v1 -z --untracked-files=all
  --ignore-submodules=all --no-renames` plus the SHA-256 of each listed file.
  Only listed files are read, so its cost follows the number of changed
  files, not the repository's size. The snapshot stores `warned` when Git
  wrote to stderr. Older records default to false. If Git warned before the
  command, an untracked file listed only afterwards may have been hidden.
  No session gets credit for it and it gets no journal entry.
  No copy of the index is kept from a listing with a warning: Git's untracked
  cache takes a folder it could not open for an empty one, warns once only and
  hides the folder's files after it is opened again.
  Git's own racy-clean check compares the content of a file too
  recently modified to trust its timestamp.
- A file listed in both snapshots changed when its content changed. A file
  listed only before is compared, on disk now, with its earlier content.
  A file listed only after changed when Git says it now differs from `HEAD`
  on disk (untracked, or one status column clean). Status codes are compared
  this way, not the index file, so another program refreshing the index does
  not spoil the comparison. A clean tracked file that a command deletes shows
  as ` D`, and `mv` of one shows as ` D` plus `??`: both paths are seen.
- The changed files are recorded as the session's edit: an observation (so
  the activity record and every peer's briefing name them), and the version
  on disk as the session's known version (so it is not refused for its own
  change). An admission made before the command is completed.

Recorded nothing, with coverage `shell_unobserved`, when the comparison is not
exact: the workspace is not the top level of a Git working tree; either
snapshot hit a bound (1,024 listed files, 64 MiB read, 4 MiB per file, 1 MiB
of status output, a symlink or special file among the changed files) or the
hook deadline; or no snapshot from before the
command exists.

**Amended 23 December 2026: a moved `HEAD` is no reason.** A file listed only
after the command is compared with its content in the `HEAD` of before when
`HEAD` moved, or when the index changed for it in a way that leaves the answer
open (`git rm --cached`, both status columns changed). So what a command that
also commits, merges or switches left uncommitted is its session's. A file
listed neither before nor after is as committed on both sides. Git may have
brought it, which the checkout run (ADR 0003) tells; it holds no uncommitted
line, so it is credited to nobody. Tests:
`tests/ownership/commit_guard/moved_head.rs`.

**Contested changes.** Another session's shell run that overlapped this one
in time could have written the same files. A file changed in this run is
attributed to neither session when an overlapping run of another session
changed it too, or when that run's changes are unknown (still running, or not
observed). The coverage is `contested`. A run whose result never arrives
stops counting after the supported lifetime of a shell call (below); one still open when its session's reply or
the session ends is closed then, with its changes unknown (ADR 0026). Two exceptions (added 24 November 2026,
for shared-checkout cases): a file this command names as a literal
write target (its whole write set parsed) is this command's, unless the
overlapping run names it too; and a Claude Code call with `run_in_background`
counts as still running for that lifetime after it started, since its process
outlives the call, so it contests other sessions' changes their commands do
not name.

**A shell call's supported lifetime** (changed 25 November 2026, PR #6
review): two hours (`RUN_LIFETIME_MS`), the longest Claude Code lets a
`run_in_background` command run; a foreground call stops at ten minutes.
It was ten minutes, so a longer run's still-open record was taken as
abandoned: another session's next edit then removed the finished edit marks
the run still needed, and the run's result credited that session's file to
the command's session. Until the lifetime has passed an unfinished run
counts as running, and the run records and marks it needs are kept. A run
whose result arrives after it (a Codex process kept alive past two hours,
for example) may have lost those marks, so all it changed is `contested`:
credited to no session. Tests:
`a_command_running_longer_than_ten_minutes_keeps_the_edit_marks_it_needs`,
`a_command_older_than_a_shell_calls_lifetime_is_credited_with_nothing`. Tests: `concurrent_commands_credit_a_change_to_the_one_that_names_the_file`,
`a_change_no_concurrent_command_names_is_credited_to_no_session`,
`a_running_background_command_contests_changes_no_command_names`. Only runs in the same physical workspace are
compared: each run record keeps the workspace's canonical root, because
changed paths are relative to it. Sessions in other repositories or linked
worktrees that share the state directory never contest each other's changes.

**Another session's hooked edits during the run** (added 25 November 2026,
issue #1). Comparing the workspace before and after a command also finds the
files another session changed through its own edit tool (Edit, Write, a
patch) while the command ran. Those were once credited to the command's
session: a later edit from that session's old read was then admitted, and
`commit --mine` refused the editor's line as written by two sessions. Now
every edit tool call that is not refused leaves an *edit mark* in
`STATE/shell/edits/`: its session, its workspace's canonical root, when it
started and finished, and each file's version just before the call (taken by
the pre-tool hook once the edit is admitted, since it may have waited while
another session changed the file) and after it (taken by the post-tool hook). The shell
post-tool hook reads the marks of other sessions in the same workspace that
overlapped the run (finished after it started, or still going and younger
than a shell call's supported lifetime). For each changed file one or more of those marks touched:

- If the marked edits, in the order they started, form one chain of known
  versions from the file before the run to the file now, the edits alone
  explain the change. The file is the editing session's, which its own hooks
  already recorded; the command's session is not credited with it.
- Otherwise (the file changed before or after an edit, an edit is still
  under way, or a version is not known) both may have changed it and the
  order cannot be known. The file is `contested`: attributed to no session
  by the command's observation, journaled for neither, and the command's
  session gets no version of it. The editor keeps the version its own write
  left, which is no longer the file on disk, so each session's next edit
  from what it last knew is refused once as stale (ADR 0005).

A changed file no mark touched is the command's as before. A mark whose post
never arrives is closed, with its result unknown, when its session's reply or
the session ends. Tests:
`tests/hosts/shell_concurrent_edits.rs` (a real command held open by a signal file
while the other session's real hooks edit), and
`an_edit_that_alone_explains_a_change_is_the_editors_and_anything_else_is_unknown`.

**A rewrite of another session's uncommitted lines** (added 25 November
2026, issue #98). A command that rewrites files across the workspace, such as
a formatter (`cargo fmt --all`), changes lines other sessions wrote and have
not committed, whether they wrote them before the command or during it. Each
changed file is classified on its own, so a contested file never makes the
command's other files contested: a file the command's session alone wrote,
reformatted by its own command, stays that session's line by line, and its
`commit --mine` can commit it. A file that no overlapping edit or run
contests but in which the command removed a line that another session's
journaled write added (or may have added, in lines that are not known), and
that the file gained since `HEAD`, is `contested`: that line was changed by
both sessions, so neither is credited with it, and the command's session
does not commit the other session's work. A file where this cannot be told
(its content before the command, now or in `HEAD` is not known) is
`contested` when another session wrote it. A command that only adds lines to
another session's file, or rewrites committed lines, is credited as before.
Tests: the `a_formatter_*` and
`a_command_adding_to_another_sessions_file_without_rewriting_its_lines_is_credited`
tests in `tests/hosts/shell_concurrent_edits.rs` (a real `sed` rewrite of two files
between two sessions' real hooks, followed by `commit --mine`). An
overlapping shell run of another session whose changes are unknown still
contests every file the command changed, as above: its writes cannot be told
from the command's, with the exceptions below.

**A reformat keeps each line's author** (added 25 November 2026, issue
#141; it widens #124's rule below from the command's own lines to every
session's). A formatter run in a shared checkout used to make
`commit --mine` refuse for every session: overlapping another session's
command, or rewriting another session's uncommitted lines, made each file it
touched no session's, new files one session alone had written included. Now,
in a file contested only because another session's shell run overlapped, or
only because the command rewrote another session's uncommitted lines (no
overlapping edit contests it, in either case), each run of changed lines is
split into groups that keep their tokens, as #124 describes. Each line a
group leaves keeps the author of the lines it removed: a line of the file
before the command is a session's when every copy of it there was gained
since `HEAD` and the journaled writes of that one session (a subagent's
count as its parent's) added it; it is committed when no copy was. A group
of one session's lines is that session's, whoever ran the command; of
committed lines, the command's session's when nothing overlapped and no
session's when something did; of several sessions' lines, or of a line not
known to be one session's, no session's. Lines without tokens (blank lines)
join the group next to them and do not decide it, and changes the line
comparison separated only by blank lines are compared as one. The rest of a
change, which alters tokens, keeps today's rules: the command's session's
when nothing overlapped and every line it removes is committed or that
session's own (#98), otherwise no session's (#124). The journal keeps a
partial entry per credited session with just its lines; when every line is
the command's session's, the file is attributed to it as usual. A file
whose lines all go to another session stays `contested` for the command's
session: it is not credited with it and gets no version of it, so the
other session's next edit is refused once as stale, naming the command
(#107). Two overlapping runs that both saw the change credit it once: an
entry with the same version and lines as one the session was given since
the command started is not written again. An earlier entry with the same
lines is an earlier write (one a revert may have undone since), so it does
not count.

Tokens depend on the file's name or extension (`language` in
[`src/ownership/reformat.rs`](../../src/ownership/reformat.rs); widened 25 November 2026, issue
#158). A word is a run of letters, digits, `_` and non-ASCII bytes; any
other byte that is not whitespace is a token of its own.

| Files | Comparison |
| --- | --- |
| Rust (`.rs`); TypeScript and JavaScript (`.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs`) | Words and punctuation. A string or character literal is one token, whitespace and all: Rust strings, byte and C strings, raw strings with any number of `#`, and character and byte literals (a lifetime's `'` opens none); TypeScript and JavaScript `'` and `"` strings (ending at their line if unterminated) and template literals with their `${...}` substitutions. A literal spanning lines is one token per line, its line break and the next line's leading whitespace included, so re-indenting the inside of a multi-line string changes it. No literal opens inside `//` or `/* */` comments (nested in Rust). A comma just before a closing `)`, `]` or `}` is dropped, since `rustfmt` and Prettier add or remove it when they wrap a list (so `(x,)` and `(x)` compare equal). |
| Markdown (`.md`, `.markdown`, `.mdx`) | Words and punctuation, commas kept, so a re-wrapped paragraph keeps its author. |
| Python (`.py`, `.pyi`, `.pyw`) | Words, punctuation and string literals (`'`, `"`, and triple-quoted strings across lines; none inside a `#` comment). A line that starts a logical line, outside brackets and strings, begins with its indentation as a token (empty for none). A call re-wrapped inside its parentheses keeps its author; a block re-indented, a statement moved into or out of an `if`, or two statements joined is a change of tokens. A line continued with `\` keeps its indentation token, so re-wrapping one is a change of tokens. |
| Other indentation-sensitive files: `Makefile`, `makefile`, `GNUmakefile`, `.mk`, `.mak`, YAML (`.yaml`, `.yml`), `.haml`, `.pug`, `.jade`, `.slim`, `.sass`, `.styl`, `.coffee`, Nim (`.nim`, `.nims`, `.nimble`), F# (`.fs`, `.fsi`, `.fsx`) | Words and punctuation, and every line with a token begins with its indentation as one, so a YAML list moved under another key, or a recipe line's tab, is a change of tokens. String literals are not read: spacing inside a quoted YAML value is taken as formatting. |
| Any other file | Its text with all whitespace removed, so words that come to touch are taken as formatting. |

In every language, trailing whitespace, blank lines and spacing between
tokens on one line are formatting. An indentation token is the line's
leading spaces, tabs and form feeds, compared exactly: a tab replaced by
spaces is a change of tokens. Python brackets are counted outside strings
and comments; an unclosed bracket (a file mid-edit) leaves every later
line's indentation uncounted, so a re-indent after it is taken as
formatting. A JavaScript regular expression literal is not recognized: a
quote inside one opens a string that ends with the line.

Cost and bound: the comparison runs only for the files above, each at most
512 KiB (the journal's version bound), at most 64 per command, within the
hook's deadline. Per file it reuses the line comparison of ADR 0028
(Myers, at most 256 edits, 4 million line comparisons and 64 MiB of compared
bytes; past that the differing middle is one change), tokenizes each changed
line once and then examines at most 4,000,000 tokens (`MAX_WORK` in
[`src/ownership/reformat.rs`](../../src/ownership/reformat.rs)). Past that, or past the
journal's 8,192 lines per side of one entry, nothing in the file is
credited by this rule and it stays `contested`. On 25 November 2026,
[PR #154](https://github.com/Langspan/LangSpan.dev/pull/154) reported one
run of `a_large_reformat_is_compared_within_the_bound` on arm64 macOS.
Comparing 8,000 re-indented lines (170 KiB) took 149 ms in a LangSpan 0.1.0
debug test build with Rust 1.100.0.

Tests (two sessions' real hooks, a real daemon, a real Git repository, a
real `cargo fmt --all` running `rustfmt`, and `commit --mine` for each
session):
`cargo_fmt_during_another_sessions_command_keeps_each_sessions_lines_its_own`,
`a_new_file_another_sessions_formatter_reformats_stays_its_writers` and
`a_token_change_during_another_sessions_command_is_credited_to_no_session`
in `tests/hosts/shell_concurrent_edits.rs`, and the unit tests of
`src/ownership/reformat.rs` (Rust, Markdown and other files; trailing commas; several
sessions' lines in one group; the work bound). For #158 (a real `sed`
rewrite of another session's file, with and without that session's command
running, then that session's `commit --mine`, which refuses):
`reindenting_another_sessions_python_block_is_not_credited_to_its_writer`,
`reindenting_another_sessions_yaml_list_is_not_credited_to_its_writer`,
`respacing_a_string_in_another_sessions_rust_is_not_credited_to_its_writer`,
and `rewrapping_a_call_in_another_sessions_python_keeps_its_writer`, whose
writer's `commit --mine` commits the re-wrapped call; and the unit tests of
string literals, Python and YAML indentation, and lexer edge cases.

**A reformat of the session's own lines during another session's command**
(added 25 November 2026, issue #124; widened by #141 above). A formatter keeps every token of the
lines it rewrites and changes only whitespace and line breaks. In a file
contested only because another session's shell run overlapped (no
overlapping edit contests it, and the command rewrote no other session's
lines), the command's change is compared line by line with the file before
it. Each run of changed lines is split into groups whose removed and added
lines have the same tokens, in order (a token is a run of letters, digits,
`_` and non-ASCII bytes, or one other non-whitespace byte); a joined or split
line is one group. A group is the command's session's when every line it
removes is one of that session's own uncommitted lines: a line the file
gained since `HEAD` that its journaled writes added and no other session's
did, counted per copy. Where tokens differ, one removed and one added line are
left out and grouping resumes after them. When every changed line is in such
a group, the file is attributed to the session as usual. When only some are,
the file stays `contested` (the reply says how many are partly the
session's) and the journal keeps a partial entry with just those lines: its
lines count for `commit --mine` and the commit guard, but the version it left
is not the session's alone, so it never makes a whole-file attribution the
session's. A line left out is credited to no session, so a hunk holding it is
refused; so is a credited line whose content the uncredited part also adds
or removes, since the journal matches lines by content. Nothing is credited
when the file has a write whose lines are not known, is not UTF-8, or its
content before the command, now or in `HEAD` is not known; nor on the paths
that contest every file (past a call's lifetime, marks not all read in time).
Since #158, a change of whitespace inside a Rust, TypeScript, JavaScript or
Python string literal, or of a line's indentation in Python and the other
indentation-sensitive files listed above, is a change of tokens. Elsewhere
(a quoted YAML value, any other file) a change of whitespace alone is taken
as a reformat; another session's command that only did that to the
session's own line is indistinguishable from the formatter. Tests:
`a_formatter_reformatting_only_its_sessions_lines_during_another_sessions_command_is_credited`,
`a_line_the_other_sessions_command_also_changed_is_credited_to_no_session` and
`a_formatter_during_another_sessions_command_still_takes_none_of_its_lines`
in `tests/hosts/shell_concurrent_edits.rs` (two sessions' real hooks, a real
command held open by a signal file, a real `sed` rewrite and `commit
--mine`), and the unit tests of `src/ownership/reformat.rs`.

**A notice before a formatter reaches another session's files** (added 25
November 2026, issue #126). Keeping the author of each line a formatter only
reformats (#141), and crediting a change of tokens to no one, keeps
attribution right, but the other session's work still changes under it and
its next edit of the file is refused as stale. Before a shell command, the pre-tool hook
reads which recognized formatters it runs (`src/shell/formatters.rs`, a
lenient reader built on the commit guard's lexer) and how far each reaches:

- `cargo fmt` in any form: every `.rs` file of the workspace. Files given
  after `--` are added to its targets, not put in their place (observed with
  rustfmt 1.11.0: `cargo fmt -- src/a.rs` also reformatted the crate root).
- `rustfmt FILE...`: those files and the modules they declare (the directory
  beside a crate root or `mod.rs`, otherwise the one named after the file).
- `prettier --write PATH...` (also through `npx`, `pnpm exec`, `yarn`, a
  path, or `prettier@N`): the files named, and every file of the languages
  Prettier formats without a plugin under a directory or a glob's literal
  directory.
- A check (`--check`), a run that prints (`rustfmt --emit stdout`, no file),
  or a Prettier run without `--write` reaches nothing. An operand that is an
  expansion, or a `cd` the reader cannot follow, reaches the whole workspace.

A file is named when another session's journaled write
([ADR 0026](0026-commit-guard-and-commit-mine.md)) changed it, it still
differs from `HEAD` in the command's own snapshot, it is in the reach, that
session is live (registered, not ended and not known to have exited, the
commit guard's rule), and its journaled lines are still among the file's
changes from `HEAD`. The journal keeps a write for a week whatever commits
it, and only `commit --mine` forgets one, so a write committed through plain
Git would otherwise be named for as long as anyone else's change kept the
file dirty, and spend the once-only notice. A line the other session added
(or removed) counts while the file adds (or removes) more copies of it than
the formatting session's own writes account for, so a `}` both wrote is not
enough. A write of unknown lines, or a file whose versions cannot be read
within the journal's bound and the hook's budget, still names the session:
the notice errs toward telling. The reply carries the notice as
`hookSpecificOutput.additionalContext` with no permission decision, so the
command runs as it would without LangSpan. It names each session and at most
eight files in all, then counts the rest; paths are cleaned and the list is
capped like a refusal's. It is given once per session for each set of
session and file pairs (the commit guard's "told" record): the same files are
not named again whichever formatter runs, and a new file in the reach makes a
new notice. Only hosts that show pre-tool context to the model get it
(Claude Code and Codex); for Cursor (and Gemini CLI, removed in ADR 0033) nothing is computed, so a
notice is not spent unread. Claude Code shows the context next to the tool
result ([ADR 0029](0029-break-alerts-at-write-time.md)), so the model reads it
after the formatter ran: it says whom to tell and how to format only one's
own files next time. The skill gives the same advice beforehand. A failure
to reach the daemon for liveness gives no notice and says so in the hook's
detail. Other formatters (`gofmt`, `black`, `ruff format`) and a formatter run
by a script or `npm run` are not recognized. Tests: `tests/hosts/formatter_notice.rs`
(two sessions' real hooks, a real daemon and Git repository), the unit tests
of `src/shell/formatters.rs` and `src/ownership/formatter.rs`, and
`the_formatter_commands_the_skill_names_are_read_as_it_says`.

**A hold instead of the notice** (changed 28 November 2026, issue #689). In
a shared checkout, one session's `cargo fmt --all` and a repository-wide
golden update rewrote other live sessions' uncommitted lines. A notice read
after the command ran came too late: the lines whose tokens changed, and any
line joined from two sessions' lines, were already no one's, so `commit
--mine` left them for everyone (a joined line is now both's, ADR 0026). The same finding now holds the command
instead: the pre-tool hook answers `deny` (coverage `denied_rewrite`) with
the notice's list of sessions and files, says how to scope the command to
the session's own files (`rustfmt FILE...`, `prettier --write FILE...`, or
only its own tests), and is decided before the run record and any admission,
so a held command leaves neither. It is held once per set of session and
file pairs, as before; the same command again runs, as a held commit does
([ADR 0026](0026-commit-guard-and-commit-mine.md)). Because a deny reaches
the model on every host, the hold is computed on every host, not only where
pre-tool context is shown. A test run with `LANGSPAN_UPDATE_GOLDEN` set
(before the command, through `env`, or exported earlier in the line) is read
as rewriting any file of the workspace, since golden files sit in several
directories: `cargo test` or `cargo nextest run` with no test filter, `-E`,
`--test`, `--bin`, `--example`, `--bench` or `--doc`. Scoped to named tests,
it is not held. Tests: `tests/hosts/formatter_notice.rs` and the unit tests of
`src/shell/formatters.rs`.

**Where the marks are, and who removes them** (changed 25 December 2026). An
open mark is in `STATE/shell/edits/open/`. When the edit finishes, its mark is
written as finished there and renamed into `STATE/shell/edits/NUMBER/`, one
folder for each ten seconds since 1970. So the end of a turn reads the open
marks alone, and a shell run's post-tool hook reads the open marks, then the
folders since its command began, earlier by as much as the clock was set back
meanwhile. No edit hook lists marks, and their number has no limit. Until then
at most 4,096 were kept, each for at least a minute, so above 68 edits a second
an edit ran without a mark.

The coordinator removes them (`src/shell/tidy.rs`), beside its owner thread. A
folder goes once no mark has come into it for two minutes and no shell run that
overlapped it is still going; an open mark goes after a day. Both are counted
on the clock since boot, so setting the time of day removes none early. While
no coordinator runs, marks stay, and the next one removes them. Marks that
0.71.0 left directly in `STATE/shell/edits/` are read and removed too.

A result the host sends again within two minutes makes no second mark, whose
versions before the edit would be unknown: the hook looks for the first one in
the folders of that time. Hosts are not known to send one again
([ADR 0014](0014-observation-spool.md)), and an outage of the coordinator is
none: the hook run that finished the mark keeps the report, and only the report
is sent again. One constant says how long the hook looks back and how long the
coordinator keeps a finished mark. Tests:
`a_result_sent_again_within_two_minutes_is_not_a_second_edit` and
`a_result_sent_again_beside_a_coordinator_that_tidies_is_not_a_second_edit`.

A shell run's hook stops reading marks at half of its remaining time. Every
file the command changed is then `contested` and its session is credited with
nothing. Tests: those of `src/shell/tidy.rs`,
`an_edit_after_a_busy_minute_is_marked_and_the_command_keeps_its_own_change`,
`marks_left_while_no_coordinator_ran_are_removed_by_the_next`,
`a_mark_that_moves_while_marks_are_read_is_seen_once` and
`marks_at_the_turn_of_a_folder_or_dated_after_now_are_read`.

The window between an edit's pre-tool hook and the tool's own write is not
seen: a command that writes the file inside it, before the tool reads and
replaces it, is taken as part of the edit. That window is the time the host
takes to run the tool after its hook returns. The window after the tool is
closed: the post-tool hook reads the edit's files on entry, before any
daemon call, and the mark keeps those versions. A command's write that lands
while the hook waits on the daemon is then a change the edit does not
explain, so the file is `contested` rather than the editor's. Test:
`a_shell_write_during_an_edits_post_hook_is_not_taken_for_the_edits`.

**Recorded once, even when the daemon fails.** The post-tool hook first keeps
the comparison's outcome (the changed and contested paths, or why the change
set is unknown) in the run record, then records it with the daemon and
completes the admission. If the daemon cannot be reached, the hook says so
and the outcome stays kept; a redelivered post-tool hook for the same call
records that outcome rather than comparing again. Each daemon step has a
request ID derived from the tool call, so a retry never records twice. Only a
recorded outcome makes a later delivery answer "already handled". Tested with
a daemon that stops answering and resumes (`tests/hosts/shell_writes.rs`). A daemon
that restarts in between keeps the admission until it runs out and marks the
session stale until its next tool call registers it again; a peer's briefing
may not name a change recorded in that window. Since
[ADR 0014](0014-observation-spool.md) the next tool-call hook run of any
session sends a kept outcome too, without waiting for a redelivery.

**Hosts.**

- Claude Code: `Bash` in PreToolUse, PostToolUse and PostToolUseFailure. A
  failed command's changes are still changes. A subagent's `Bash` call is
  the subagent's own session, as its edits are
  ([ADR 0004](0004-automatic-peer-briefing.md)): a file its parent holds is
  held from it, and what its command changed is its own version. Test:
  `a_subagents_shell_write_is_its_own_sessions_not_its_parents`.
- Codex: `Bash` in PreToolUse and PostToolUse. Verified from the Codex source
  at tag `rust-v0.171.0` (the installed CLI's version), not from a captured
  event: `exec_command` emits `tool_name: "Bash"` with
  `tool_input: {"command": …}`
  (`codex-rs/core/src/tools/handlers/unified_exec/exec_command.rs`), and the
  PostToolUse for it is sent only once the process has exited, under the
  originating tool-use ID, including when a later `write_stdin` poll observes
  the exit (`unified_exec.rs`, `write_stdin.rs`, `tools/context.rs`).
  `write_stdin` itself emits no PreToolUse.

Coverage values: `admitted`, `denied`, `denied_stale` (before, literal forms);
`shell_observing` (before, no decision, compared after); `shell_observed`,
`shell_unchanged`, `contested` (after); `shell_unobserved` (either).

For a user-level install (Claude Code and Codex), a command `cd DIR && REST`
with DIR a plain absolute path and no `cd`, `pushd`, `popd`, `source` or
`eval` in REST is placed in DIR's checkout under the session the file tools
use there: its writes are observed, and its commit guard is decided there.
A `git push` in REST is still refused, as any push joined to another
command is. Writes REST makes outside DIR are not observed. If DIR is
not in a Git repository or a project-level hook covers it, the event's cwd
is used.

## Never covered

- Writes outside the workspace, in ignored files, inside nested repositories
  or submodules.
- Writes by a process that outlives the tool call: a background job, a
  daemon, Claude Code's `run_in_background`. Only what changed by the time the
  post hook ran is attributed to it. A `run_in_background` call does contest
  other sessions' unnamed changes while its process runs, for at most two
  hours after it started (see "Contested changes" and the amendment of 20
  December 2026); a job a command backgrounds itself (`&`, `nohup`) is
  not known to be running and contests nothing.
- Changes made by anything outside the hooks while the command ran (an
  editor, the owner, an unhooked tool) are attributed to the command's
  session. Another session's overlapping shell run and its hooked edit tool
  calls are detected (see "Contested changes" and "Another session's hooked
  edits during the run").
- A change of ignore rules during the command can make a previously ignored,
  unchanged file appear new.
- Files over the bounds, non-Git directories, a workspace root below its
  working tree's top level.
- A write before the command that the parser could not name is not
  prevented, only observed after.
- BSD `sed` (macOS) reads `sed -i 's/a/b/' f` as a backup suffix of
  `s/a/b/`; the parser reads the GNU form, so it may admit `f` for a command
  that then fails. It never admits fewer files than either form writes,
  except for a BSD backup file named by a non-empty separate suffix.

## Consequences

- Shell coverage is partial and the docs, `doctor` and the coverage values
  say so. It is not a sandbox and it fences nothing: like every admission it
  is cooperative.
- Every `Bash` call now runs the hook twice, with three short Git processes
  each time, inside the existing 1.5 s budget. The pre-tool snapshot may use
  two thirds of the remaining time so a decision is still possible.
- `STATE/shell/` holds one small file per running or recently finished
  command. A finished run is kept while a running run overlaps it, a running
  one for at most a day; at most 4,096 are kept. `STATE/shell/edits/` holds
  one small owner-only file per recent edit tool call, so each edit tool
  call's hooks write one more file; the coordinator removes them.
- `STATE/shell-changes/` holds, per workspace and file, a change note: the
  last shell command known to have changed the file, its session, its command
  line (redacted and capped at 120 bytes, as the run record now keeps it) and
  the version it left (issue #107). A file the command is credited with, or
  one it is withheld from only because it rewrote another session's
  uncommitted lines, is noted; a file another session's overlapping run or
  edit could have written is not. When another session's next edit of the
  file is refused as stale and the version on disk is still the one the note
  records, the refusal says "changed by a shell command of `<host>` session
  `<id>`: `<command>`" instead of "changed outside any reported edit"; a
  later reported edit by a different session is named instead. Notes expire
  after a week, at most 256 are written per run and 4,096 kept per workspace.
- The parser is a second grammar to keep conservative. A form is added only
  with a test that names its targets and the disqualifiers that go with it.

## Design input adopted

Cases and techniques adopted from a design study of shell-write handling:
snapshotting only dirty files with `HEAD` as the "before" of every clean
file; seeing deletions and renames of clean files; content comparison for
recently modified files (Git's racy-clean check provides it); a `contested`
outcome for overlapping runs; heredoc bodies never parsed as shell; no
denial during a merge, rebase or conflict; no decision for a command that
only runs a script. Kept from LangSpan's own design: an explicit
admit/deny for literal forms, including new files, and an honest
`shell_unobserved` instead of failing open silently.

## A heredoc that rewrites a file

Recorded 25 November 2026, after the launch validation and the second
capability review.

**What happened.** A session that read a file earlier, and rewrote it whole
with `cat > path <<'EOF' … EOF`, was not refused, and a change another
session made since that read was lost. The parser stopped at `<<` ("input
redirection, a heredoc or process substitution"), so the hook gave no
decision and the command was compared after it ran. That comparison recorded
the whole file as this session's change, and nothing compared it with the
version the session read. A whole-file `Write` of the same content from the
same old read was refused once as stale (ADR 0005), and `sed -i` over the
other session's lines was held; of the
bench's rewrite scenarios, the heredoc is the one that gets past both.

**How it was found.** The scenario bench of the launch validation (at
`9eaf3a8`, host-shaped events fed to the installed binary, not a live host)
failed scenario 5s: "admitted, B's change lost". A parser can set a heredoc's
body aside and still read the command's redirect, so that
`cat > notes.md <<'EOF'` names `notes.md` as the write target; that is the
fix below.

**Decision: built 28 November 2026 (issue #24).** The target of `cat > path` with a
heredoc is literal, so this is not the general case of B5 that
[ADR 0024](0024-write-check-and-landing-depth-beyond-the-launch-bar.md)
leaves for later. One form is added to the grammar: the whole command is
`cat`, one literal `>` target (`cat > path <<'EOF'` or
`cat <<'EOF' > path`) and one heredoc whose body is skipped up to a line
that is exactly its delimiter, with nothing after that line. The body is
never read as shell. The target is then admitted like any `> path`: a
current holder gives `deny`, a stale known version gives the once-only stale
refusal of ADR 0005, and another session's recent lines give the refusal of
ADR 0028. The delimiter is a word of letters, digits and `_`, in single or
double quotes or bare. Each of these still gives no decision: a second
heredoc or any other command on the first line; a bare delimiter whose body
holds `$`, a backquote or a backslash (the shell would expand or run them,
and a backslash at the end of a line joins it to the next); text after the
closing line that is not one line of known forms (below); `>>`, `<<-`,
`<<<`, `2>`, or a target of `/dev/null`. The
break check of ADR 0029 still reads only the body of a quoted delimiter.
Tests: `a_cat_heredoc_names_its_target_and_each_disqualifier_gives_no_decision`
and `a_heredoc_body_is_never_read_as_shell` (parser),
`a_heredoc_rewrite_from_an_old_read_is_refused_once_then_admitted`
(`tests/hosts/shell_writes.rs`: scenario 5s through the real hook, daemon, Git and
`/bin/sh`), and
`a_heredoc_write_over_a_peers_lines_is_refused_and_an_unsure_one_gets_no_decision`
(`tests/ownership/line_ownership.rs`, on the Claude Code, Codex and Cursor shell
tools).

A line after the closing one runs next, as after `;`, so since 29
November 2026 it is read by the same rules: `EOF` then `cat notes.md`
admits `notes.md`, and `EOF` then `rm b.txt` admits both files. More than
one line after it, or a command the parser does not know (`git status`,
`python3 fix.py`), still gives no decision. A real Claude Code session
wrote `cat notes.md` there, unasked. The break check still reads the body
only when nothing follows it.

The launch validation's scenario bench (host-shaped events fed to the
installed hooks, not in this repository) was re-run on 29 November 2026:
scenario 5s passed 3 of 3 runs, the rewrite refused as stale. A real
Claude Code 2.1.332 session's heredoc rewrite from an old read was refused
once and admitted after a reread, keeping the peer's line, in 3 of 3 runs
of the final prompt ([evidence](../evidence/heredoc-rewrite/README.md)).

## A variable given a literal path

**Decision: built 28 November 2026 (issue #24).** Agents often name a file
once and use it twice: `F=a.txt; sed -i s/a/b/ "$F"`. The value is in the
command line, so the write set is still certain. A part of the command that
is only assignments (`NAME=value`, with no quote before the `=`) keeps each
value, and a later word that is only `$NAME`, `${NAME}` or `"$NAME"` is read
as that value before the forms above are matched. Each of these still gives
no decision:

- a variable never assigned earlier in the line (its value would come from
  the environment, such as `$HOME` or `$1`);
- an assignment that does not always run in this shell: one after `&&` or
  `|`, or before `|` (a pipeline's parts run in subshells). After `;` the
  next part always runs, whatever came before;
- a prefix assignment (`F=a.txt touch $F`), since the shell expands the
  word before it assigns;
- an empty value, or one with a character outside letters, digits and
  `._-/+,:@%`, so the shell can neither split nor expand it where it is
  used;
- a variable inside a longer word (`"$F".bak`, `dir/$F`, `"$F x"`), or any
  other expansion (`${F:-x}`, `$F` in a value);
- a name the shell gives a meaning of its own: `IFS`, `RANDOM`, `SECONDS`
  and the other Bash and zsh names that are read-only or change as they are
  read (`plain_name` in [`src/shell/parse.rs`](../../src/shell/parse.rs)).

A heredoc's command is not widened: a variable there gives no decision.
Scripts are not part of this. Tests:
`a_variable_assigned_a_literal_path_earlier_names_that_path` (parser) and
`a_variable_assigned_a_literal_path_is_admitted_as_that_path`
(`tests/hosts/shell_writes.rs`: a hold denied through the real hook and daemon,
and the command run by `/bin/sh`). No real host has run one yet.

### A `for` loop over literal words

**Decision: built 29 November 2026 (issue #24).** A command that is exactly
`for NAME in W1 W2…; do BODY; done` is written out as `NAME=W1; BODY;
NAME=W2; BODY` and read by the rules above, so each pass is admitted as its
literal form and one held file denies the loop before it runs. Each word
must be a value the variable rule accepts (no glob, quote, expansion or
`..`); at most 64 words. Anything else gives no decision: text before or
after the loop, newlines instead of `;`, a nested loop (`for` and `done`
are not programs the parser knows), an empty word list, a name the shell
treats specially, or a body with any part the parser does not know. A glob
such as `for f in *.txt` is still compared after the command ran. Tests:
`a_for_loop_over_literal_words_names_each_passs_targets` (parser) and
`a_for_loop_over_literal_words_is_admitted_as_each_literal_form`
(`tests/hosts/shell_writes.rs`: a hold denied through the real hook and daemon,
the command run by `/bin/sh`). No real host has run one yet.

## After a script: the lines it replaced

**Decision: built 29 November 2026 (issue #24).** A script (`python3
fix.py`, `./x.sh`) stays unknown before it runs. After it ran, the post-tool
comparison already has each changed file's version before and after it.
Of the lines the command removed or replaced, those that another live
session's journaled write added in the last 30 minutes (`LINE_HORIZON_MS`,
matched by content as in ADR 0028) are named in the tool result: one
notice, opening `LangSpan replaced lines.`, with the file, the lines and
the session, at most 1,200 bytes, labelled as coordination data. Nothing
is undone. It is given once: a redelivered post-tool hook finds the run
already handled. A file another session's own edit changed while the
command ran, a file the command only reformatted, a file that is not text
in both versions, and a coordinator that cannot say which sessions are
live give no notice. It is computed for every observed shell run, so a
literal form admitted before it runs gets it too. A host whose post-tool
reply takes no context (Antigravity) gets none. Code:
[`src/hook/shell_overwrite.rs`](../../src/hook/shell_overwrite.rs). Tests:
`the_notice_names_the_session_the_file_and_the_lines` and
`the_notice_is_bounded_however_many_files_it_names` (unit), and
`a_script_that_replaced_a_peers_recent_lines_is_told_once`
(`tests/hosts/shell_writes.rs`: the real hook, daemon, Git and `/bin/sh`; a
script that changed only its own lines gets none). On a real Claude Code
session it reached the agent after a heredoc with a command after it, which
had no decision, rewrote a peer's line
([evidence](../evidence/heredoc-rewrite/README.md)).

## Amendment (20 December 2026): an open or background run lasts while its process does

An open run, or one started in the background, contested every unnamed change
for two hours. A lead's background `agy -p` launch lasts as long as its agent,
so every file the agent's commands wrote (Blender exports, ffmpeg output,
generated files) went to no session, as did a parallel agent's. A foreground
record whose post hook never came did the same for two hours (issue #1903).

When a comparison meets another session's open or background run, LangSpan
now reads this user's processes once (`process::own_command_lines`) and the
coordinator's registered sessions (`shell::running`):

- **Ended.** No live process's arguments hold the start of the run's
  recorded command. The time it was first seen ended is noted
  (`shell/ended/`). A run that started after that note no longer overlaps
  it; the run that saw it, and any run already going, is still contested,
  since the end could have fallen inside it.
- **Launcher.** It is alive and a registered session's process (not known
  to have exited) is among its descendants. The agent's own commands and
  edits are recorded under the agent's session, so the launch contests only
  the files it names, for every session.
- **Writing.** Alive otherwise: it contests as before.

The match uses the command up to the first character a record or host may
have changed (a quote, an escape, `[redacted]`, a control or non-ASCII
character), at least 12 bytes, and only for Claude Code (`zsh -c … eval
'<command>'`) and Antigravity (`zsh -c <command>`), whose shells were seen to
keep it in their arguments. A shorter key, another host, or an unreadable
process table leaves the run writing. Two runs whose commands start alike
match each other's process: one that ended then counts as alive, or as a
launcher when the live one launched a registered agent; it never counts as
ended while either runs.

Tests: `a_background_command_seen_ended_stops_contesting_runs_that_start_after`,
`a_background_launch_of_a_registered_agent_contests_only_what_it_names`
(`tests/hosts/shell_writes.rs`; real processes, hook and daemon) and the unit tests
in `src/shell/running.rs`. On a real host: a Claude Code background launch of
Antigravity CLI 1.6.1 whose agent wrote a file through `python3 -c`; the file
was contested before the change and credited to the agent after.

## Amendment (21 December 2026): a command that parses whole writes only what it names

When another session's command parsed whole, its named files are every file it
can write, so it contests only a change to one of those, whether it is still
running or finished. Before, a parsed command that named nothing still
contested every unnamed change while it ran: a 16-minute `langspan land` line
kept a worker's Blender output from being credited to it. The run record keeps
`writes_only_named`; a record without it is read as before.

The parser also takes, as writing nothing: `grep`, `ls`, `wc`, `head`, `tail`,
`pwd` and `sleep`; and `langspan land` and `langspan status`, which change no file of the
caller's checkout. `cd DIR` is followed only when no part writes a file, since
a target after it would be relative to a directory not tracked.

## Amendment (23 December 2026): the snapshot uses Git's untracked cache

Most of a snapshot's `git status` was listing directories for untracked files.
Git has a cache for that, kept in the index, and only a command that writes
the index fills it. The hook writes neither the user's index nor their
configuration, so `src/shell/kept_index.rs` keeps a copy of the index in
`STATE/git-index/`, one per checkout, and passes `core.untrackedCache` with
`-c`. Median `git status` on the development Mac under load, 20 to 30 runs:

| Files | before | with the cache | cache and file system monitor |
| ---: | ---: | ---: | ---: |
| 3,799 | 32 ms | 13 ms | 20 ms |
| 200,000 | 577 ms | 209 ms | 32 ms |

- A copy belongs to one state of the user's index (device, inode, size and
  times). When that changes the copy is made again, by the same `git status`
  that answers.
- A hook has too little time for that in a large checkout (12 s with 100,000
  files), so the coordinator makes the copy too, with 60 s for it: when a
  session begins, and when a hook tells it that the copy is missing or older
  than ten minutes. One process makes a copy at a time, by a lock file in
  `STATE/git-index-turns/`; a hook waits for it as long as its deadline
  allows. The coordinator runs no filter program and no file system monitor,
  Git's own included.
- A copy carries the time its reading began. Git looks again at a file or
  directory changed no earlier than its index, so nothing that changed while
  the copy was made is missed. A copy Git did not write, say on a full disk,
  is not kept.
- The settings passed also make Git compare change times, whatever the user's
  say, so a file or directory whose earlier time was put back is looked at.
- What differs from `HEAD` when a session starts is read with the same status
  by the coordinator, after its answer, from that copy. This reading takes
  attributes from the empty tree, so that no filter program runs, and never
  makes a copy: what Git notes then is not what it would note for a command.
  A file whose change time is later than the session's start counts as changed
  since then.
- Writing a copy runs no hook and touches nothing in the Git directory.
- A copy is made in a directory of its own and renamed when whole, so hooks at
  work at once each answer and the last one's copy stays, and a hook stopped
  half-way leaves nothing that is read. Its files have mode 0600 in a 0700
  directory. Making a copy removes the checkout's older ones, any that was not
  renewed for a day (its worktree may be gone), and half-made ones after ten
  minutes.
- The cache does not see an untracked directory become a repository of its own
  or stop being one. When what is listed shows either, Git is asked as before.
- Git compares change times by the second. When a file or directory changes in
  the second Git noted for it and its modification time is put back (`rsync
  -a`, `tar`, `cp -Rp`, `touch -r`), Git could not tell. So after Git has
  written a copy, `src/shell/index_times.rs` reads the times it noted in it.
  The copy is kept only if every change time is from a second before the copy
  was begun, or the modification time is no earlier than that second, which
  makes Git look again. A later change then always has another change time.
  The times are those Git compared, so nothing can slip in between. Without a
  copy this hook's answer stands, and the next hook makes one.
  When the copy was begun is told by the earlier of two clocks, this machine's
  and that of the state directory, which can be on a network drive. An index
  of a version other than 2 to 4, or one split in two files, is not kept.
- The cache relies on directory times, so it is used only on APFS, HFS+, ext4,
  XFS, Btrfs and tmpfs. Elsewhere, with `GIT_DIR` or `GIT_INDEX_FILE` set, or
  when anything about the copy fails, Git is asked as before.
- A side effect: right after a clone or checkout every file is as new as the
  index, and Git compared all their contents at every hook until the user's own
  `git status`. Now it does so once.

Git's file system monitor (`core.fsmonitor`) is not started. It is one process
per worktree, about 8 MB each, which stays until it is stopped or its worktree
is removed. A user who has turned it on gets its gain in the hooks,
not in the coordinator's copy.

## Known limit: BSD `sed -i` on macOS

The parser reads `sed -i` in its GNU form, where `-i` takes no argument. BSD
`sed` on macOS reads the next word as a backup suffix, so `sed -i 's/a/b/' f`
there treats the script as the suffix and fails or edits the wrong thing.
LangSpan may then admit `f` for a command that does not change it. The admission
expires on its own and the after-the-fact comparison records nothing, so no
wrong attribution follows. The fix is to read `sed -i` per platform; it is not
done.

## In combination with region admission

A shell target is always held whole-file (ADR 0012): a command says nothing
about which part of a file it changes.
