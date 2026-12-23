# Checks and landing

**For:** developers who want a recorded check of an exact tree before
branches or commits reach the team's integration branch.
**Covers:** `check run`, `check status`, `integrate check` and `land`; landing
your own commits under the repository's gate; `promote` and stop-the-line;
how an agent's push to the default branch is routed; automatic checks after
a session's writes; flaky tests; and worked examples.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)) and a registered
workspace.

## Compare revisions during review

Run `langspan review --since REV` to compare a reviewed commit with the current working tree. To compare two commits, add `--to REV`. The output identifies commits and trees separately, lists files changed at each step, and shows which observed checks ran on the candidate tree. A docs-only commit can change the tree. A rewritten commit can retain it. If the history exceeds 64 commits, the comparison shows the net change between the two endpoints.

Use `langspan review handoff --summary TEXT --checking-for TEXT --concern TEXT` to leave a concern for the next reviewer. A later `langspan review` carries that concern forward. Record a disposition with `langspan review resolve C1 --disposition addressed --evidence TEXT`, using the identifier from the review. Concerns and handoffs stay in the local state directory.

Historical check coverage depends on retained coordinator events. The view reads up to 20 pages within the latest 20,000 event sequence numbers and reports missing coverage. A fresh state directory has no local checks for earlier reviews. See the [retained two-reviewer trial](../evidence/review-delta.md).

## Check a tree

The CLI implements `check run`, `check status`, `integrate check`, and `land`.

| Command | What it does |
| --- | --- |
| `check run` | Records its command and result with a Git-tree ID, including tracked files and untracked files that Git does not ignore. Different before-and-after trees or an unfinished command produce an inconclusive result. |
| `check status` | Compares the recorded tree with the current one. |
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
in the MCP result's `inconclusive` field:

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

`integrate check --symbols` (`symbols: true` on `langspan_integrate_check`)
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
the evidence a later `land` with them uses. Through MCP, pass `rebase` and
`adapt_renames` to `langspan_integrate_check` and then to `langspan_land`.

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
`--ready` is refused before the gate (issue #1936): the refusal names each
ready commit by short ID and producing session and gives the `--ready`
command, and with `--json` lists them under `ready`. `--alone` lands only
the named commits, or the session's own, anyway. Handoffs are read from the
coordinator's latest 64 messages of the workspace; one older than that, or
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
> way, finds no project there and fails; earlier releases tested the
> branch before the change and passed on code it never ran (issue #1886). Use
> `$PWD` as the project root, and fail if the project isn't there:
>
> ```sh
> [ -f project.godot ] || { echo "gate: run me in the checkout to test" >&2; exit 2; }
> ```
>
> List under `policy` the other files your gate reads from the branch's
> copy, such as helper scripts in another directory or a checker's source,
> as paths from the repository's top, at most 63. `$LANGSPAN_GATE_POLICY`
> names the policy checkout. This repository's `scripts/land-gate.sh` takes
> its helpers from `dirname "$0"`, builds `tools/gate-checks` from the
> policy, and tests the current directory.

In this repository, Tier 1 checks content, generated docs, engineering
knowledge, fixed sleeps, ratchets and the Rust functions named in model READMEs.
It also checks that each rendered task skill fits in 4,096 bytes, and that no
test's own time limit is longer than the time nextest lets that test run
(`.config/nextest.toml`), or passes test-integrity a `--deadline` under 60 s.
An `// INVARIANT:` note on a limit that is never meant to be reached allows it.
Workflow changes also run actionlint.
Rust changes run format and `cargo clippy --all-targets -- -D warnings` for
the changed packages, so a test that no longer compiles, or code with a clippy
warning, is refused too. A change to a library crate under `crates/`, the root
`Cargo.toml`, `Cargo.lock`, `clippy.toml`, the toolchain file, `.cargo/` or
`.config/` lints the whole workspace instead. The ratchets include the caps on test files that
define their own `fn git(` or `fn hook(` (`scripts/ratchets/file-ceilings.tsv`).
Docs-only and scripts-only changes skip Cargo. The checks run in parallel
lanes: ratchets, the content check, format with the other small checks, and
Cargo. A timeout refuses the push. On macOS, Tier 1 runs Cargo without the
`SDKROOT`, `CPATH` and `LIBRARY_PATH` that `/usr/bin/python3` adds, so the
gate and your own Cargo runs reuse one another's build in a shared target
directory.
Tier 1 refuses a landing while the repository it lands to has an open issue
labeled `main-red`. It reads the repository from the URL of the remote that
`.langspan/land.json` names (`origin` by default) and asks `gh issue list`.
The check runs beside the other lanes and has 10 s in all, so it adds no time
to a passing gate, and an open issue stops the gate at once. Until the issue
is closed, only reverts may land. Every commit in the landing must:

- carry a line `Fixes-main-red: #N` naming an open `main-red` issue
  (`Fixes-trunk-red: #N` still counts);
- say `This reverts commit SHA.`, as `git revert` writes it, for a commit
  on main;
- hold exactly that commit reverted onto its parent, with no conflict, so
  it changes nothing else;
- revert a commit that broke main (see below).

While the issue is open, a landing with a merge commit is refused: a
main-red repair must be plain revert commits.

Which commits broke main comes from the reports the `github-actions` bot
wrote in the issue's body and comments (`The Linux checks ended with
failure on main at SHA`, or `The macOS checks ...`); text people wrote
there is ignored. A reverted
commit qualifies when it is one of those red commits or comes before one,
and came after the last commit that was green on the checks that failed:

- for a Linux report, the newest main commit whose main runs all passed;
- for a macOS report, the main commit the newest successful macOS
  post-merge run tested (named in its `macos-postmerge-SHA` artifact).
  A scheduled run that finds main's head already tested passes without
  that artifact, so the gate reads up to the 30 newest successful runs and
  skips those without one;
- for a report that names neither, either one.

The platform is the one the report's first line names; a failed test's
name elsewhere in the report doesn't change that.

If none of those 30 runs tested a main commit your clone knows, the
gate can't check a revert of a macOS failure and refuses it. Fetch main
first. If that doesn't help, dispatch `macos-postmerge.yml` with
`sha=` set to a main commit known to be green (`gh workflow run
macos-postmerge.yml -f sha=SHA`), wait for it to pass, then land again.

When the issue has no bot report, the reverted commit must have landed
after main's last green run. The gate fetches these with `gh` calls
that run side by side inside the check's 10 s; a failed call refuses the
landing. Checking a revert needs Git 2.40 or later (`git merge-tree
--merge-base`); an older Git refuses it with that reason. If someone edits
the bot's own issue body, the gate can't tell and reads the edited text.

The message alone is never enough: the gate rebuilds the revert itself.
Merge reverts (`git revert -m 1`) and reverts made with `revert.reference`
write other messages and are refused. A repair that isn't such a revert
needs the owner's explicit
approval. The refusal names the issue and each refused commit with its
reason, and the gate log marks each revert it lets through with
`TRUNK-RED REPAIR: COMMIT reverts SHA for #N`. The gate doesn't comment on
the issue, since a comment would add a GitHub call that can fail on the
landing path. When `gh`
is missing, isn't signed in, runs out of time or fails, or the remote isn't
on GitHub, Tier 1 refuses the landing too and says why; run `gh auth status`,
fix what it reports and land again. No setting turns the check off. Tests
that run the gate put a fake `gh` first on `PATH`.
Tier 1 also runs `gate-checks test-integrity diff` without blocking the landing
and appends one JSON line per run to the gate log. It reads Rust with its
parse engine, which reads the files with tree-sitter, so it tells a string or
comment opened on an unchanged line, a moved test, and code that never
compiles (under `cfg(any())`, or in a file no crate root reaches through
`mod`) apart from a weakened test. The record holds `findings`, `engine`
(`parse`), `parse_verdict` and `renamed_tests`. A parse engine that runs out
of time leaves only the file-level findings (deleted or renamed test files,
golden files, CI and test selection) in the record, with `engine_warning`.

The parse engine is linked into `gate-checks` (the `tree-sitter` and
`tree-sitter-rust` crates), so there is nothing to install. It keeps a cache of
`mod` declarations, by blob, in `langspan/test-integrity-cache.json` under the
repository's Git common directory, so every worktree and gate checkout shares
it; the cache is a trusted input, like `.git/hooks`, and a cache written by a
different build of `gate-checks` is ignored.
`--require-parse` (or `LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE=1`) makes a parse
engine that times out or fails fail closed: `findings` gains a
`parse_engine_incomplete` finding (not in `parse_verdict`) and the run exits
1, so the change goes to review instead of passing on the file-level findings
alone.
Tier 1 must never pass `--require-parse`: its 3.0 s deadline and a cold cache
would turn a large diff into a `parse_engine_incomplete` finding. Use it where
the deadline is generous. `--deadline SECONDS` bounds the parse engine; Tier 1
passes 3.0 s, and without the flag it is 60 s, because a CI run starts with a
cold cache and a large diff must not time out at random under
`--require-parse`.
The text engine, which matched changed diff lines, is retired; `--engine` is
still accepted for one release (`parse`, `auto` and `both` run the parse
engine, `text` exits 2). The pull request workflow below passes
`--require-parse`.

Besides removed tests and assertions, the parse engine keeps an assertion or a
helper call only if it runs under no condition it lacked before. A new `if`,
`else`, `match` arm or loop around it flags, as does the right side of `&&` or
`||`, a closure not known to run, or an earlier `if c { return; }`,
`let ... else { return }` or statement whose macro arguments hold a `return`;
a reformatted or removed condition is fine. A closure, or a function passed by name, runs when
it is called in place, bound to a name the function then calls, or passed to a
known invoker: `for_each`, `try_for_each`, `fold`, `try_fold`, `any`, `all`,
`find`, `find_map`, `position`, `rposition`, `retain`, `retain_mut`, the
`sort_by`/`sort_unstable_by` and `max_by`/`min_by` families, `reduce`,
`partition`, `unwrap_or_else`, `map_or_else`, `map_or`, `or_else`, `and_then`,
`get_or_insert_with`, `or_insert_with(_key)`, `spawn`, `scope` and
`catch_unwind`. A lazy adapter (`map`, `filter`, `filter_map`, `flat_map`,
`inspect`, `take_while`, `skip_while`, `map_while`, `scan`, `from_fn`,
`repeat_with`, `successors`) counts only when the same chain ends in a consumer
(`collect`, `count`, `sum`, `product`, `last`, `nth`, an eager invoker, `max`,
`min`, `unzip`), is passed to `extend` or a consumer, or is what a `for` loop
iterates. These names are trusted only when no function anywhere in the
repository's Rust, at the base or head, could be the one called: one of the
same name taking `self` and as many other arguments, for a method call, or as
many arguments in all, for a path call, and any `fn` of that name the parser
does not see as a function (one a `macro_rules!` writes). One `git grep` per
revision finds them, cached by tree, and the files are parsed, cached by blob.
A repository's own `for_each` or `and_then` may never call its closure, so a
closure passed to it is a condition, as is every closure when the lookup fails
(`engine_warning` says so). An assertion inside a macro other than `assert!`
and its kin (`assert_eq!`, `assert_ne!`, `assert_matches!` and the
`prop_assert` family), `vec!`, `format!`, `format_args!`, `print!`,
`println!`, `eprint!`, `eprintln!`, `write!`, `writeln!`, `matches!`, `dbg!`,
`panic!`, `todo!`, `unimplemented!`, `unreachable!` and `proptest!` is under
that macro as a condition: a macro may drop its input. `debug_assert!` and
its kin are not on that list, since release builds skip them. A listed name,
the assertion macros included, that the repository defines or imports at that
revision is not trusted either: `macro_rules ! NAME` (also `r#NAME`), a rename
`as NAME`, or a one-line `use` of a non-std `...::NAME` (found by the same
`git grep`; if it fails, every listed macro counts as not running its input).
So an `assert_eq!` redefined at the head flags, and one redefined at both the
base and head does not. A listed macro's arguments are read as tokens, not
expressions, so an argument counts as run only when it is a whole listed macro
call, such as `vec![assert_eq!(x, 1)]` or `&format!(..)`; anything else in it
(a closure, `if`, `match`, `&&`, `||`, a block) is under that macro as a
condition, and an assertion's message arguments (after its condition, or after
both operands) run only when it fails. Anything else is a condition.

A test that stops calling a helper that asserts flags, including a helper in an
unchanged file of the same crate directory (looked up with `git grep` only for
the dropped names and cached by blob; if the lookup fails, the dropped call
flags and `engine_warning` says so), unless the helper's assertions moved into
the test under the call's conditions; a local variable of the helper's name
does not keep the call. An assertion moved out of the test into a function it
calls always flags, as does an edited assertion, even one that only gained an
argument when a function's signature grew. In a 50-commit sample, excusing
either changed no commit's verdict, and each excuse could hide a weakening: a
vacuous or mutated operand in the callee, or an inserted tolerance or mode.

A `cfg` newly gating a test or its module that does not always hold flags
(`new_cfg_gate`, such as `feature = "x"`, a platform, or a name `build.rs`
declares). A test renamed with an unchanged body is listed under
`renamed_tests` and is not a finding, unless a `::`-suffix of its full nextest
name (module path from the file, then the inline modules) matches a
`test(...)` filter in `.config/nextest.toml` (such as the `slow_` prefix the
fast lane skips) or an entry of the quarantine named in `.langspan/land.json`
(its full test name, in the same test binary when the file tells which), at
the base or head, or either file cannot be read: then it is a
`renamed_into_filter` finding, or `renamed_into_quarantine`, naming the
quarantine file, for a quarantine entry. It ignores assertions after a
statement that always leaves the block (so moving assertions after the
`panic!` of a `#[should_panic]` test flags): `return`; `panic!`, `todo!`,
`unimplemented!` or `unreachable!`, with any delimiters or path;
`std::process::exit`, `std::panic::panic_any` or `std::panic::resume_unwind`,
written with `std::` or `::std::`, from `process::` or `panic::`, or through a
`use std::process::exit` (in braces too) and its `as` alias; a block holding
one; an `if true` around one, or an `if`/`else` with one in every branch; or a
`let` whose value is one. It also ignores assertions inside a nested `fn`, under `if false` or `if !true`, under a
`cfg` that cannot hold, and in a `#[test]` that also carries
`#[cfg(not(test))]`.

Known limits:

- Data flow: an assertion kept word for word whose operands changed meaning
  (a value computed differently, a variable rebound earlier), or a condition
  that is false but not written as a literal (`if 1 == 2`).
- Early exits: `?`, `loop {}`, `break`, `continue` or a `match` arm that
  returns.
- Panics in helpers or under conditions: a `panic!` or exit inside a called
  function, under an `if` that is not literally `true`, or written another way
  (an exit function imported under another path or a glob, a `use` split over
  lines, a `match` whose every arm panics, a constant that is `true`).
- Runtime gates: a test that returns early on `cfg!(feature = ...)`, an
  environment variable or a skip flag, and features or targets CI never
  builds.
- Selection by name outside `.config/nextest.toml` and the quarantine: a CLI
  `-E` filter in a script or workflow, `ci-test-times.tsv`, or a shard list.
- A loop whose header changed to iterate nothing (`0..0`), since a loop
  counts by its pattern; a lazy iterator stored in a variable and
  consumed later, which counts as not run (and flags); an invoker on the list
  that skips its closure (`unwrap_or_else` on `Some`); a macro redefinition
  through a `use` spread over several lines; and dropped method calls, which
  are not tracked.
- Extra flags (noise): the redefinition lookup reads the whole repository, so a comment that says `as dbg` (or `as` before any listed
  macro name) anywhere, or a `use` that imports a listed name into one file,
  makes that macro untrusted in every file; and a `return` inside a closure in
  a macro's arguments guards the statements after it.

To measure the parse engine on history,

```sh
bash scripts/gate-checks.sh test-integrity sample OUT.json --count 50 --rev origin/trunk
```

runs it over the last 50 first-parent commits that touch Rust, each with the
gate's 3.0 s parse deadline, and writes its counts per commit and in total. A
commit whose parse engine timed out or failed counts as incomplete, never as
clean, and stays out of the `denominator` of `parse_flag_rate`. With
`--labels FILE` (JSON `{"COMMIT": "genuine|benign|noise"}` or TSV
`COMMIT<TAB>LABEL`; a third TSV column, the old text-only label, is ignored)
it also reports the noise rate (noise-labeled flagged commits over the
denominator) beside the raw flag rate, lists the flagged commits that still
need a label, and says whether criterion 4 is met: noise under 5% and nothing
left unlabeled.

On pull requests,
`.github/workflows/test-integrity.yml` escalates flagged test, golden-file or
CI-selection changes to human review. The `Test integrity` check fails until an
`OWNER`, `MEMBER` or `COLLABORATOR` account (not the author) approves the
current head commit. A reviewer GitHub App listed in `REVIEWER_APPS`
(`tools/gate-checks/src/hosted/test_integrity/reviewers.rs`, matched by bot
login and numeric user id) can also approve it, but only when every finding is
a modified (not deleted) golden file, the findings are for the approved head
(or its merge ref) and the diff touches no hosted policy path; any other
finding, including a deleted golden file, still needs a human. The allowlist holds one app, `langspan-reviewer[bot]` (user id 368378232). The check is not required on the `main` ruleset until
after the burst proof. The workflow adds the
`tier-2` label as a visible marker and never removes it automatically; the
`tier-2` label must exist in the repository.
Point `LANGSPAN_GATE_TARGET_DIR` at a persistent build directory outside
the checkout to keep the build warm.

The landing runs this repository’s gate from a separate checkout of the fetched
base. Its scripts resolve delegated checkers beside themselves. Their working
directory contains the candidate. The check record names both trees.

Every push to `main` starts the full Linux lane on GitHub, and
`macos-postmerge.yml` runs macOS after merge. When either fails,
`gate-checks ci-main-red` opens or updates one issue for that platform,
labeled `main-red`. The owner chooses a repair or revert. The same command
closes the issue once a later run of that platform passes on main, and
comments with the green commit. Nothing is reverted automatically.

Claude Code sessions in this repository can close an issue as completed only
on green main CI. A `PreToolUse` hook in `.claude/settings.json` runs
`.claude/hooks/issue-close.sh` before each Bash call. A command whose text
names no `gh`, or names `gh` but none of `close`, `api`, `comment`, `review`,
`create`, `edit`, `body-file` or `--body`, passes there at once. Any other goes to
`gate-checks issue-close`, built and cached by `scripts/gate-checks.sh`. If
that build fails or the guard doesn't answer within 25 s (a first build after
a change to `tools/gate-checks` can take longer), the wrapper denies the
command, and the build goes on in the background for the next call. The
guard reads each command
on each line and between shell operators, with continued lines joined and
`#` comments left out. A here-document's body inside `"$(cat <<'EOF' ...
EOF)"` is part of that argument. A body fed to a shell such as `bash`, or an
unquoted delimiter's body holding `$(` or a backtick, is read as commands.
Any other body is data and is left out, so apostrophes in prose can't pair
quotes across bodies. When a command doesn't parse, such as one with an
unclosed quote, the hook denies it if `gh` appears outside that data. A close is
`gh issue close`; `gh api` on `repos/OWNER/REPO/issues/N` with
`state=closed`, or with a JSON body (`--input`), whose state the hook can't
read; or `gh api graphql` with `closeIssue`, `updateIssue` to `CLOSED`, a
field set to `CLOSED`, or a query it can't read (`--input`, an `@file`
field, or `$(...)` or backticks in a field). The same guard checks text
this command would publish. It reads `--body`, `--title`, `--comment` and
`--body-file`, including a here-document fed to `-`. For `gh api`,
`-f` and `--raw-field` stay literal, and `-F` and `--field` read `@file`
for any file name. `@-` is unread stdin. `@@` is a literal `@`. A GraphQL
mutation is checked in the query and in every variable. Any other write is
checked on each `body`, `title` and `comment` field, including a nested
name such as `comments[][body]`, and on a readable `--input` file. A `GET`,
a GraphQL query, or `gh api` with no fields and no `--input` publishes
nothing, so the guard does not scan it. Blocked text, including a session
link, is denied as `name:line`, and the denial does not repeat that text. A
body, title or comment the guard cannot read (a command substitution,
`--editor` or `--web` with no body, `@-`, or a `--body-file` or `@file` it
cannot read) is denied too. A missing `--input` file is left alone, because
that call sends no body. The guard publishes nothing itself.

A command that closes no issue and publishes no body passes at once, without
a `gh` call. A close with
reason "not planned" passes unless the issue is labeled `main-red`, which
the hook reads with one `gh issue view`, or the close names no issue number
(a GraphQL close). Those need green main CI like any other close, so closing
the red issue can't unblock the gate; a `gh issue view` failure denies the
call. For any other close the hook picks a
commit: the first 7 to 40 digit hex ID in `--comment` that is on
`origin/main`, or else the head of `origin/main`. It lists that commit's
workflow runs on `main` with `gh run list --branch main --commit SHA`, and
denies the call, with the reason, unless every run finished with conclusion
`success`. No runs, a run still in progress, a `gh` failure, an unknown
`origin/main`, an error in the hook or a check that takes over 20 s deny it
as well, because Claude Code runs a call whose hook fails or times out. Only
the head of each update to `main` gets runs, so name that head in the
comment, or leave the ID out to use the head of `origin/main`. The hook
takes the repository from `-R`/`--repo` (before or after `issue close`), an
issue URL, the API path or a `GH_REPO=` prefix. It checks only the Bash
tool's commands. In this repository, use a `Closes-after-green: #12`
commit trailer to have landing close issue 12 after Linux, Windows and
macOS CI pass for the landed commit. Use `Refs #12` for related work.
The hook guards against slips, not evasion. It doesn't see a close in:

- a command run through `bash -c`, `eval` or backticks;
- words split by quotes, such as `"g"h` or `clo""se`;
- a script written from a here-document and run later
  (`cat > fix.sh <<'EOF' ... EOF`, then `sh fix.sh`);
- a here-document fed to a shell it doesn't name, such as
  `"$CMD" -s <<'EOF'`;
- a double-quoted command substitution, such as `x="$(gh issue close 5)"`,
  even when a here-document inside it feeds a shell, or when it sits inside
  a here-document's argument.

It also denies some commands that close nothing, because it can't read them:

- an apostrophe in a `#` comment before a here-document;
- a double-quoted `$( )` inside another one, with an apostrophe in its
  here-document body;
- a quoted here-document delimiter whose line ends in a carriage return
  (CRLF line endings).

Repositories opt into promotion checks with `.langspan/promotion.json`,
alongside the version 1 landing configuration. It identifies the push workflow,
its policy files and required jobs, and the platform and command for independent
full verification. Promotion checks the hosted definition against the protected
default branch once enrolled, or the candidate’s first parent during enrollment. The local verifier
comes from the first parent when present and otherwise from the default branch.
Promotion runs the local command in a detached checkout and stores the result
under `STATE_DIR/promotion-proof/`.
Its Cargo target in that directory is exclusive to the full verifier.
A change of parent, tree or verifier requires fresh evidence.

In this mode `promote` disarms outstanding promotion auto-merges. An open
issue, a missing full result or an unreadable response holds promotion.
A one-shot `promote` reports the hold. If it cannot read or disarm outstanding
auto-merges, it returns that error before requesting more evidence.
The follower records retryable holds in `last-hold` beside its log and checks
again. After a followed push fails postsubmit, the follower can promote a
repaired integration tip that contains the push and passes its own first-attempt
checks. The promotion candidate still needs its own proof.
Outside a Git checkout the follower reports the missing landing configuration and exits.
Read `state.json` beside the log for the latest decision and its `run_id`.
Read `runs/RUN_ID.json` in the same directory for that run's decisions,
evidence and outcome without starting a follower. The follower keeps the
last 50 follower runs and every run that ended in `failed`. When an
invocation hands work to the active follower, its record says `handed_over`.
The last 50 handoffs have their own records beside the follower runs. Delivery can be
synchronised while an issue or missing receipt still holds admission. Each
follower checks at most 240 times within four hours. An unfinished hold keeps
its deadline and retry count across restarts. If Git times out while checking
whether the repository is enrolled, a pending hold uses its next retry. At the
limit the follower records the failed wait and names the repository owner.
If the starting terminal closes, the running coordinator takes the checkout
lock and continues the pending promotion. Its service needs Git, the same
repository access through `gh`, and the configured verifier. It checks the
destination refs, PR, queue membership and check evidence before advancing.
The journal records the actor, candidate tree, PR, observed workflow run IDs
and attempts, next action, deadline and remaining probes. When the follower
finishes in the `synchronised` state, its receipt records `terminal: true`.
If the checkout disappears, the coordinator records its path and stops
the obligation.
If an enqueue is uncertain or its confirmed entry disappears, the repository
owner must reconcile the PR and queue before starting a new follower.
The coordinator can record expiry for journals created by older versions.

For a promotion with a hosted-run allowance, set
`LANGSPAN_PROMOTION_BUDGET` on the initial invocation. For example,
`{"remaining_hosted_runs":12,"costs":{"push":2,"open":3,"edit":0,"enqueue":7}}`
reserves the repository's expected downstream attempts before each action.
Set each cost to cover all workflows the action can trigger, including
completion watchers and the destination push after enqueue. Other supported
actions are `close`, `disarm` and `merge`. An omitted cost or insufficient
balance holds the action. The journal retains a reservation if its reply is
lost. Reading an existing entry spends zero. Reconcile scheduled workflows
and other producers separately when several share a ceiling.
An incomplete Actions inventory holds a budgeted follower. A follower with
no spending limit records the inventory error and still applies its normal
admission and required-check rules.
A repaired workload can change source files and dependencies. Its exact hosted
run must use the trusted workflow and declared verifier files. When a green
promotion delivers a repair, the recovery record retains the failed check,
the verified replacement and the merge receipt.
After repair, closure and full verification it resumes snapshot publication.
On the qualified branch the follower enqueues the verified PR at its exact
head. The qualified ruleset requires the `Content`, `Linux` and `Workflows`
checks and a merge queue that merges with merge commits, `ALLGREEN`, one
entry built and merged at a time.

A restart reads the PR's queue
entry. The watcher listens for enqueue events on the configured branch.
Qualification verifies that each supported producer's enqueue starts a sweep.
Scheduled reconciliation remains a fallback. The watcher removes in-flight
entries on red and records any merge that already completed.
Before enqueue, the follower records the PR and head under
`refs/langspan/queue/<hex-encoded branch>/enqueue/`. The watcher records
each removal before requesting it. After a restart, it reads the original
entry and saves the outcome as `confirmed_absent` or `already_merged`.
If an open PR can still enter the queue, the watcher reports
`admission_unconfirmed`. If the base moves during its history scan, it
records both tips and checks again before reporting `hold_effective`.
After the authorized repair and passing proof the follower can queue the same PR
again. Until qualification the client holds the final merge. See
[the activation drill](../plans/merge-queue-qualification.md). Removing the policy file from an enrolled branch keeps promotion held.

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
| `max_batch` | Optional; default 20, at most 10000: the number of landings one promotion may carry before `promote` warns. |
| `promote` | Optional; default `false`. When `true`, the landing that pushes a batch then starts `promote --follow` in the background, and its output and `--json` (`promotion`) give the follower's log. Nobody runs `promote` by hand: landed work reaches the default branch through its required checks. A follower that can't start leaves the landing in place and prints `Not promoted:` with the reason. |
| `repair_checks` | Optional: a map from a failed check or platform name (such as `"Linux"` or `"Linux build"`) to a focused verification command run on a repaired candidate before retrying full promotion. |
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

When you accept a worker's change, submit it in the same review handoff.
Use the producer's session and the full commit ID you reviewed in the
registered checkout. For a separate clone, fetch the reviewed commit first.

```sh
langspan review handoff --rev "$sha" --summary "$review" --submit --session "$producer"
```

The handoff submits the commits from the fetched integration branch to the
reviewed tip, oldest first. You identify the tip's producer with `--session`.
LangSpan checks local `commit --mine` reflogs for the same producer on each
earlier commit. A merge, another producer or an unattributed ancestor requires
you to name the reviewed commits explicitly.

If your review system already recorded acceptance, have its completion handler
run `langspan land COMMIT... --submit --session "$producer" --json` with the
full reviewed commit IDs, oldest first. Give each logical change its own
submission. Keep the private JSON receipt path. The producer can exit.
The supervisor runs the repository gate. It makes up to three attempts when
a fetch, connection or push-turn failure interrupts a landing. Each failure
goes in `owner.log` beside the receipt. If the budget runs out before a push,
the receipt records the cause, attempt count and next action.
After a machine restart, repeat the submission with the same session and IDs.
The owner checks the saved push candidate against the fetched destination
before another attempt. For a `push_unknown` receipt, resubmitting the same
IDs checks the destination again. With `"promote": true`, confirming the
push starts or resumes its promotion with the original deadline and budget.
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
`commit_oid` to promotion and release evidence for the later phases.
Held work keeps its receipt through repair and the next green verdict.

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

LangSpan can read the saved local promotion proof. You can also record the
declared `full` command on its declared platform with
`langspan check run WORKSPACE --name full-gate -- COMMAND...`.
Use the verifier's exact arguments in a checkout of the base. Both passing
and failing records can explain a refusal. Promotion still requires its own
full verification.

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
| Stop the line | Separate: a promotion's recorded red still holds every landing that doesn't name it. |

This repository's gate names failed tests from nextest's summary
(`scripts/gate-tests.sh`): a test that passed a later try isn't named, and
on the base only the named tests run.

### Quarantine a flaky test

A test that fails under load but passes on the base would refuse every
landing until someone fixes it. A quarantine lets landings continue for up to
14 days while the fix is tracked. Name the file in `land.json`
(`"quarantine": ".langspan/quarantine.json"`) and list each test as the gate
names it, with its open issue and its last day (UTC):

```json
{"version": 1, "tests": [
  {"test": "langspan::graph a_flaky_test", "issue": 1134, "expires": "2026-12-18"}
]}
```

`langspan setup repository` offers a quarantine when it creates `land.json`.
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
For example, `git cherry origin/trunk trunk` marks equivalent patches with
`-` and unmatched patches with `+`. Inspect each candidate before landing.
A cherry-pick changes commit IDs, so a commit range alone can include work
already landed.

In this run of langspan 0.16.0, `land.json` named `trunk` and the gate `["sh",
"-c", "test -f notes.txt"]`, and the commit was the session's own:

```text
$ langspan land 40997ee --session claude-code.carol
Landed 050db4eafc9a245942489bb61324569bd2eb6db4 on origin/trunk, on check lsh1-check-47a8a55e234533989099da83bfc364a8 for exactly its tree. Your local branches were not changed.
LANDED 050db4eafc9a245942489bb61324569bd2eb6db4 on origin/trunk: 1 commit(s), the gate passed on exactly its tree.
```

## Ship commits and open a pull request

When the repository merges through pull requests instead of pushing directly to
an integration branch, ship your `commit --mine` commits to a pull-request
branch without touching the shared checkout and open or update its pull request
in one command:

```sh
langspan ship BRANCH COMMIT... --pr --title TEXT --body-file FILE [--base BRANCH] [--remote NAME] [--root DIR] [--json]
```

After cherry-picking `COMMIT...` onto `REMOTE/BRANCH` (or the default branch
when `BRANCH` is new) and pushing a fast-forward, `--pr` looks up an open
same-repository pull request for `BRANCH` targeting `--base` (default: the
remote's default branch) on GitHub through `gh`, ignoring fork pull requests
with the same branch name. If one is open, it updates its title and body with
`gh pr edit`; otherwise it opens one with `gh pr create`. It prints the pull
request number and URL and never merges. Every `gh` call names the host from
`REMOTE`'s URL (`gh api --hostname HOST`, `-R HOST/OWNER/REPO`), so an ambient
`GH_HOST` for another GitHub installation cannot redirect the lookup or edit.

With `--json`, the result includes a `pr` object with `number`, `url`, and
`action` (`created` or `updated`). Before pushing, `ship --pr` checks that
`REMOTE`'s fetch and effective push URLs target the same GitHub repository and
refuses split fetch/push remotes or multiple push URLs. On a non-GitHub remote,
when `gh` is missing from `PATH`, or when `gh` exits non-zero, `ship --pr` exits
1 with the same diagnostic messages as `promote`; if `gh` fails after the push
succeeded, the error names the pushed branch and commit so rerunning the same
command opens or updates the pull request without pushing again. See
[Ship your commits to a pull-request branch](commits-in-a-shared-checkout.md#ship-your-commits-to-a-pull-request-branch)
for push, conflict and `--sync` details.

## Promote the integration branch with one pull request

```sh
langspan promote [--merge | --dry-run | --follow] [--root DIR] [--json]
```

`promote` keeps one pull request open from the integration branch
`.langspan/land.json` names (`onto`) to the remote's default branch. It uses
your own `gh`, signed in.

```mermaid
flowchart LR
    Promote["promote"] -->|"gh"| PR["One pull request:<br/>onto to default branch"]
    PR -->|"lists landed commits,<br/>Fixes #N per issue"| Body["Title and body"]
    Promote -->|"--merge, head pinned,<br/>every check passed"| Merge["Merge commit or squash"]
    Promote -->|"a check failed"| Red["Tells the coordinator:<br/>stop the line"]
```

*Figure 5. `promote` keeps one pull request from the integration branch to the
default branch up to date, merges it only when every check on the pinned head
passed, and reports a red head to the coordinator.*

The pull request lists the commits that landed since the last promotion
merged, as ID and subject, and gets a `Fixes #N` line for each issue they
close, so GitHub closes those issues when it merges. A squash merge leaves the
integration branch's older commits off the default branch. So `promote` leaves
out the commits of every recent pull request merged into the default branch
whose head is in the integration branch's history, from whatever branch it
came. With none yet, it counts from the default branch. When a merged
promotion's head can't be placed in the integration branch's history, the
body says the list may repeat changes already promoted, and `--merge` still
merges: what merges is the pull request's tree either way.

A run opens the pull request, or brings its title and body up to date, or does
nothing when the default branch already has every change.

`--merge` and the follower request a merge commit so the default branch's
history includes the checked integration head. If repository settings or
default branch rules disallow merge commits and allow squash, `promote`
reports the restriction and requests a squash merge. If both methods are
disabled, it stops.

Before opening a pull request and after a successful merge, `promote` checks
whether the integration branch contains the current default branch. If it
doesn't, it takes the push turn and merges the two committed heads. This brings
release changes such as the changelog back to the integration branch. When the
default branch has a squash promotion the integration branch lacks, the merge
counts from the integration branch's commit that promotion carried, so content
the integration branch removed since isn't brought back. In a
content or change-versus-delete conflict, the integration branch's version
wins. A rename conflict that Git cannot settle leaves both branches alone.
The command reports the paths for review. A busy turn or a red promotion line
defers this merge until a later run. Local edits stay in the checkout.

For repositories without the separate promotion policy, the options behave as follows.
The enrolled follower retries holds and waits for the qualified queue as described above.

| Option | Effect | Exit |
| --- | --- | --- |
| `--merge` | Pins the merge to the checked pull request head. GitHub must report success for every required check, or every reported check when the branch rules are unreadable. While a required check runs, it requests auto-merge at the same head. | 0 when it requests a merge or auto-merge. 7 while checks run with unreadable rules or GitHub's head differs. 1 when a check fails. |
| `--dry-run` | Prints the title and body and changes nothing. | |
| `--follow` | Runs `--merge` until nothing waits. While GitHub checks or auto-merges the pull request, it waits a minute and runs again. Once it merges, the next run merges the default branch back (under the gate when that makes a new tree) and opens one pull request for what landed meanwhile. It stops when nothing waits, a check failed, a repair is pending or a run failed, and after four hours or 240 runs. Its last line, `The follower stopped:` (`--json`: `stopped` and `next`, and `failed` when a run failed), says which and what to do. Every landing starts a follower again. One follower runs per checkout: a second one tells the first to run once more and exits, so a start that arrives twice still opens one pull request. `--json` gives each run as `runs`. | The last run's exit; 1 when a run failed. |

The default branch's own rules, such as reviews or a merge queue, still apply.
`land.json` can change three promotion settings:

| Key | Effect |
| --- | --- |
| `"snapshot": true` | The pull request comes from `promote/COMMIT`, a branch pushed once at the integration branch's head. Later landings leave its checks running. A failed snapshot is replaced when a newer head repairs a reproducible failure (or after an infrastructure failure or superseded head). A snapshot that GitHub reports as conflicting is replaced once the newer head contains the default branch. Closing or merging the snapshot deletes its branch. |
| `"commit_override": true` | For a squash promotion, the PR body ends with a `BEGIN_COMMIT_OVERRIDE` block listing each landed conventional subject for release-please. It skips subjects containing `@`. For a merge commit, release-please reads the landed commits directly. |
| `"repair_checks": {...}` | Maps a failed check, job, or platform name (for example `"Linux"`, `"Linux build"`, or `"*"`) to a focused command that verifies a repaired candidate before `promote` retries full promotion. |

The title is always conventional: `feat: land N change(s) from BRANCH`,
`fix:` when nothing landed is a feature, else `chore:`. See
[ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md#promotion).

`promote` works only with a `github.com` remote. With any other remote,
including `--dry-run`, it changes nothing and exits 1:

```text
origin is not a github.com remote; promote opens its pull request on GitHub through gh
```

The tests run `promote` against real Git with a stand-in for `gh`; no run
against GitHub is recorded in these docs.

### Batches

Nothing holds a green branch back to collect more landings: `promote --merge`
while the required checks run asks GitHub to merge once they pass, so nobody
has to run it again. Each run prints the
batch, the number of landings it carries and how long ago the oldest landed
(its commit's committer time, which `land` sets), and `--json` gives it as
`batch`. The pull request body records the batch size, the oldest landing's ID
and its time. A batch over `max_batch` adds a warning to the output and to the
body.

## Stop the line while the integration branch is red

When `promote` finds a check failed on the integration branch's head, it tells
the coordinator, and `langspan land` then holds every commit that doesn't say
it fixes that failure. A held landing pushes nothing, exits 7, and says which
commit is red and what it waits for. To land a fix now, add this line to its
message, with the red commit's ID (at least 7 digits):

```text
Fixes-promotion: 3f9c2a1
```

```mermaid
flowchart LR
    Red["promote: a check failed<br/>on the head"] -->|"tells"| Coord["Coordinator"]
    Coord -->|"land without<br/>Fixes-promotion"| Held["Held, exit 7;<br/>queued with a session"]
    Coord -->|"land with<br/>Fixes-promotion"| Lands["Lands now"]
    Green["promote: every check<br/>passed on a later head"] -->|"lifts the hold,<br/>runs the queue in order"| Queue["Each through the gate;<br/>session told how it ended"]
```

*Figure 6. A red integration branch holds every landing that doesn't name the
failure it fixes; a green promotion lifts the hold and lands the queue in
order.*

The hold lifts once `promote` finds every check passed on a later head.
If GitHub already merged that head while the coordinator still showed red,
run `langspan promote` again. It checks the merged promotion for the current
integration head before recording green and running the queued landings.

| Topic | Behavior |
| --- | --- |
| Queue | With a session, a held landing is also queued, and `land` returns at once (still exit 7, nothing pushed) so the agent can take its next task. |
| Running the queue | When a promotion passes, `promote` runs the queue in the order it was queued, each landing through the same gate as any other, and sends the session a message saying how it ended (landed, conflict or gate failure) for its next turn. |
| Landing again while queued | Keeps the first place. |
| Storage | One file per landing under `land-queue/` in the state directory. |
| Inspect a landing | Run `langspan land-queue WORKSPACE --onto BRANCH` to see who holds the push turn and who is waiting for it. After a promotion runs a held landing, check the session's message for its result. |

### Route promotion failures and verify repairs

When a required promotion check fails, `promote` identifies the first failing required job (preferring the earliest failed sub-job in the same workflow run when the required check is an aggregator), reads its failed log through `gh run view --job ID --log-failed`, and routes one bounded notice to the responsible live landing session.

- **Owner fallback.** If attribution is ambiguous, no landing session is recorded, or the responsible session has ended, `promote` routes the notice to the landing owner (in `promote`'s output and the latest owner-only notice for that repository and branch under `STATE_DIR/promote-repair/owner/`) with the exact next step.
- **Untrusted log data.** `promote` strips ANSI escapes and control characters, redacts secrets, validates source paths against the candidate commit's Git tree, labels the excerpt as log data, and keeps every notice within 400 bytes. Duplicate check events and follower restarts produce one notice per failure.
- **Suppress unchanged failures.** For a reproducible compile, lint, format, or test failure, an unrelated landing that neither touches a blamed file nor declares `Fixes-promotion:` does not launch a repeat promotion (`result: "repair_pending"`, exit 1). Infrastructure failures (timeouts, runner shutdowns, network errors) and superseded heads (rewritten integration history) are handled separately and are not suppressed.
- **Focused verification before retry.** When a repaired candidate arrives, `promote` runs the matching `repair_checks` command in a temporary checkout of that exact commit without holding the push turn. A missing check command or a host OS different from the failed job’s platform keeps promotion pending. If focused verification fails, full promotion stays suppressed and one diagnostic notice is routed. Once focused verification passes, `promote` retries full promotion with the normal required checks and gated merge-back, recording elapsed timings from first failure to notification (`failure_to_notice_ms`) and to the first corrected candidate (`failure_to_corrected_ms`).

If the result says `not_configured`, add the failing build or test command to
`repair_checks` in `.langspan/land.json` and commit the configuration. For
example, a Rust workspace whose failed Linux check is `cargo check --locked
--all-targets` can use `"repair_checks": {"Linux": ["cargo", "check",
"--locked", "--all-targets"]}`. Run `langspan promote --merge` from the
checkout containing that configuration on the affected platform.

See [ADR 0054](../adr/0054-landing-gate-declared-in-the-repository.md#stop-the-line)
and the [promotion repair replay](../evidence/promotion-repair.md).

## An agent's push to the default branch

In a hooked session, an agent's `git push` that would update the remote's
default branch (the branch `REMOTE/HEAD` names) does not run. The hook refuses
it, every time, with the landing command to run instead:

```text
LangSpan: push routed to landing. main is the default branch of the remote, and a push to it goes through landing: ...
Run `langspan --state-dir DIR land WORKSPACE --onto main --name CHECK refs/heads/feat --apply --rebase --check-again -- TEST_COMMAND` ...
```

```mermaid
flowchart LR
    Push["Agent's git push"] -->|"pre-tool hook"| Dry["git push --dry-run --porcelain,<br/>same arguments"]
    Dry -->|"updates, forces or deletes<br/>the default branch"| Routed["Refused: run land instead"]
    Dry -->|"other branches and tags"| Pass["Runs"]
    Push -->|"destination unknown"| Refused["Refused, saying why"]
```

*Figure 7. The hook dry-runs an agent's push; a push that would change the
default branch is refused with the landing command, and a push whose
destination it cannot work out is refused too.*

The agent fills in a check name and the project's test command. The branch is
named in full (`refs/heads/feat`), so a tag of the same name is never landed in
its place.

To learn where a push goes, the hook runs it first as `git push --dry-run
--porcelain` with the same arguments. The push is routed when the dry run would
update, force or delete the default branch, whether through a refspec, a mirror
remote, `push.default`, `remote.pushDefault` or a configured
`remote.origin.push`. Pushes to other branches and tags pass.

### What an agent's push may use

The hook checks every push a command runs by where it goes: on its own, after
`cd DIR &&`, beside other commands, in a substitution, or as the text of
`sh -c` or `bash -c`. One push to the default branch holds the whole command.
Words are never a push: mention `git push` in a commit message, a note, a
heredoc, a search or a file name.

A push may use `-u`, `-q`, `-v`, `-f`, `-d`, `-n`, `--force-with-lease`,
`--tags`, `--[no-]follow-tags`, `--all`, `--mirror`, `--prune`,
`--[no-]atomic` and `--[no-]progress`. Set anything else with `git config`
(not `git -c`). A refusal says what to change.

| Refused | Example |
| --- | --- |
| Its destination is not in the text | `git push origin $BRANCH`, `cd "$DIR" && git push`, `xargs git push` |
| It names no branch after a command that changes the branch | `git switch feat && git push`; write `git push origin feat` |
| It skips the check | `--no-verify`, `git -c …`, `--git-dir`, `GIT_DIR=…`, `git send-pack` |
| The same command defines the alias it pushes with | `git -c alias.x=push x`, `alias g=git; g push` |
| Git runs it for each step | `git rebase -x 'git push'`, `git submodule foreach git push` |
| Any other option, or `--` | |
| Its dry run fails, lists no refs or does not finish in the hook's time | |
| It names no remote and goes to a URL that two remotes share once their logins are left out | `alice@host:repo.git`, `bob@host:repo.git`; name the remote. |

The hook does not see a push that the command's text does not show: one in a
script file, in a variable (`$g push`), in another language's code, or in text
piped into a shell.

### What is never refused

| Push | Result |
| --- | --- |
| From another checkout, to a URL no remote has, or with no `REMOTE/HEAD` | Runs. Set the remote's HEAD with `git remote set-head origin --auto`. |
| From your own terminal | Never touched. |
| With `git config langspan.defaultBranchPush direct` set in the repository | The hook refuses none of these; agents push the default branch directly. |

See "Routing an agent's push" in
[ADR 0007's decision](../adr/0007-check-evidence-integration-and-landing.md#decision).

Tests use real daemons, CLI commands and local file remotes. Hosted branch
protection and native-agent workflows remain unverified. See
[ADR 0007](../adr/0007-check-evidence-integration-and-landing.md) for command
syntax, input limits, and the gap between a successful push and recording it
locally. `langspan_integrate_check` and `langspan_land` expose the same
operations to agents (below).

## Automatic checks after a session's writes

Off by default. Turn it on for one workspace:

```sh
langspan check auto WORKSPACE --name tests --timeout-s 600 -- cargo test --workspace
langspan check auto WORKSPACE          # show the setting
langspan check auto WORKSPACE --off
```

```mermaid
flowchart LR
    Writes["Session writes, then<br/>PostToolBatch or Stop"] -->|"hook never waits"| Daemon["Daemon"]
    Daemon -->|"sessions paused for the<br/>debounce, at most 30 s"| Run["Command on the exact<br/>working tree"]
    Run -->|"a session writes again<br/>and the tree changed"| Run
    Run -->|"check record"| Told["Sessions told once at<br/>their next briefing point"]
```

*Figure 8. After a session's writes, the daemon waits for the workspace's
sessions to pause, checks the exact working tree, restarts on a newer tree,
and tells the sessions the result once.*

After a session writes files and reaches the end of a tool batch (Claude
Code's `PostToolBatch`) or of its reply (`Stop` on Claude Code and Codex), the
daemon runs the command. The hook never waits for it. Cursor and Antigravity
have no such event hooked, so their sessions start no automatic check.

| Rule | Detail |
| --- | --- |
| Debounce | The daemon waits until the workspace's sessions have paused for `auto_check_debounce_ms` (default 2000) and at most 30 s, so a burst of batches runs one check. |
| Tree | The exact working tree, taken as `check run` does. |
| How it runs | Without a shell, in its own process group. |
| Time limit | Default 1800 s, at most 3600. |
| Restart | If a session writes again while it runs and the tree changed, it is stopped and the new tree is checked. |
| Stop | Changing the command or `--off` stops a running check. |

### The result

The result is an ordinary check record of that tree (`check status` shows it,
`land` can use it). The sessions it ran after are told once, at their next
briefing point (a completed tool call, the next batch, or the next prompt):
passed, failed with the exit code, stopped at its time limit, or inconclusive.
The notice has the tree ID and, unless it passed, up to 20 of the last output
lines, redacted and labeled as the command's own text. When the output is that
of `cargo test`, `go test -v` or `pytest`, the failing tests it named are
listed, and compared with the session's baseline when it has one (below).

The command runs as you, with the daemon's environment, outside the agent
host's sandbox and permission prompts: code an agent writes runs without the
host asking. A command that looks like it holds a secret is refused; pass
secrets through the environment. See
[ADR 0030](../adr/0030-automatic-checks-after-write-batches.md).

### Which tests a write broke

A session's baseline is the newest result of the same check (name and whole
argument list) with named tests whose tree was taken before the session's
first write. That is a `check run` you made before the agents started, or an
automatic run after another session's writes. A run during which any write was
recorded is no baseline. The session's results are then compared with it, test
by test:

```text
LangSpan: the automatic check tests failed (exit 101) after your writes, on working tree 4b1c9e2… (took 41.0 s; recorded as check 7f3a…).
2 new failures: parser::rejects_empty, parser::keeps_order.
1 already failing before your writes: net::times_out.
1 fixed since before your writes: old::was_broken.
This tree also holds writes by codex session bob since the check before your writes.
```

A test the baseline did not name, or skipped, is listed as failing and not
named by the check before. The writers are the other sessions whose writes
were recorded between the two trees.

With no baseline, or output no parser recognizes, the result is reported as
before. To give every session a baseline, run `langspan check run WORKSPACE
--name NAME -- COMMAND...` with the automatic check's command before the agents
start. The comparison never changes the record: `check status` and `land` see
the same failure.

### Whose edit broke the build

When a failing check's errors name a file (rustc, `path:line: error` and tsc
forms), LangSpan tells the session that edited that file, even if another
session's writes started the run. It tells the others whose file it is
([ADR 0030](../adr/0030-automatic-checks-after-write-batches.md#whose-edit-broke-the-shared-build-issue-703-built-28-november-2026)):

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

| Option | Applies to |
| --- | --- |
| The first `--timeout-s` (before the first `--`) | The regular command. |
| `--timeout-s` after `--on-interface-change NAME` | The wider command (default 1800 s). |

Both commands are refused if they look like they hold a secret.

```mermaid
flowchart LR
    Regular["Regular command<br/>finishes"] -->|"index reports an<br/>interface notice"| Wider["Wider command,<br/>same tree"]
    Regular -->|"body-only change, or no<br/>other file mentions it"| Done["Nothing extra"]
    Wider -->|"passed: kept,<br/>failed: broke"| Told["Changer and sessions on<br/>mentioning files told"]
```

*Figure 9. When a session's writes change an exported name other files
mention, the wider command runs after the regular one, and its result is told
to the changer and to sessions on the mentioning files.*

When the source index reports that a session's writes changed an exported name
that other files mention (an interface notice), the wider command runs after
the regular one finishes, on the same tree, with the same rules: no shell, its
own process group, canceled and restarted with the regular command when a
session writes again and the tree changes. LangSpan runs the owner's whole
command and never adds paths to it, so a dependency the index misses still
gets tested. A body-only change produces no notice and runs only the regular
command. A change no other file mentions runs nothing extra.

The wider result is an ordinary check record under its own name, graded `kept`
when it passed and `broke` when it failed. The session that made the change,
and any session working on or having read a mentioning file, are told at their
next briefing:

```text
LangSpan: the automatic check ran its wider command. Interface change to parse_upload in core/src/lib.rs: "pub fn parse_upload(a: u32, b: u32) -> u32" -> "pub fn parse_upload(a: u32) -> u32": the wider check all failed (exit 101); files that mention it: cli/src/main.rs (a name lookup, not resolved uses). On working tree ...
```

The mentioning files come from the index's name lookup. The line shows at most
8 of them and counts the rest; a session working on any of them, shown or not,
is told. The line also says how many source files the index could not read in
full. If the index has no complete scan of the workspace, no interface change
can be found: the regular result says so and the wider command does not run.

### Tests that flip on unchanged code

Two results of the same check on the same tree, with no write recorded in the
workspace between them, that disagree about a test are one flip of that test.
The same check means the same name and command, compared by its whole argument
list, not the shortened command line `check status` shows.

| Source of a second result | Rule |
| --- | --- |
| A rerun of a failing automatic check | Only one that named a failing test and took at most `flaky_rerun_max_s` (`config.json`, default 30, 0 turns it off). It is run once more on the same tree, stopped after at most that long; a longer one is not run again. |
| Two `check run`s of one tree | Compared when no write was recorded between or during them. |
| A write recorded while either run goes, even one undone | Neither is compared. |
| A command that looks like it holds a secret | `check run` learns nothing from it. |

The rerun is not a record: the first run's failure is the result, in `check
status` and to `land`, whatever the rerun found. A test the output names as
skipped (`ignored` in `cargo test`, `--- SKIP:` in `go test -v`, `SKIPPED`,
`XFAIL` or `XPASS` in `pytest -v`) neither passed nor failed in that run, even
when the run passed, and is not compared.

A test that flipped at least twice in its last 20 such runs is known to flip,
until it has gone 50 runs without one. Its failures are then labeled in the
briefing, and still count as failures:

```text
1 failure named in its output: net::times_out (known to flip on unchanged code, 2 of 14 runs). Every one is of a test known to flip on unchanged code; the check still failed.
```

```sh
langspan check flaky WORKSPACE [--name NAME] [--json]
tests  "net::times_out"  runs 14  flips 2  last flip 3h ago
langspan check flaky WORKSPACE --forget net::times_out [--name NAME] --request-id ID
```

`--forget` clears what was learned about a test, including its last result, so
its next failure is not labeled. A test or check name that looks like a secret
is refused (`secret_in_test_name`) before anything is recorded: such a name is
never learned, so there is nothing to forget. The MCP tool
`langspan_flaky_tests` reads the same list.

Only test names are kept, in the local event log; no output, and nothing is
published. Names are read from at most 4 MiB of output (at most 100 names and
10 KiB per run); a runner LangSpan does not recognize teaches nothing.

## Worked examples from finished, checked tasks

When a check of the working tree passes (`check run` or an automatic check),
and it started after a session's last write, that session's task can be kept as
a worked example.

| Rule | Detail |
| --- | --- |
| Needs | A task line (the prompt summary, so nothing is kept with `--prompt-summary off`) and a write outside test files. |
| Keeps | The task line, the files the session changed, the definitions its writes were placed in (names, paths and signatures from the source index), and the indexed definitions those call that it did not write. It never keeps code. |
| Which check | Only the first passing check after the last write keeps one. |
| How many | A workspace keeps at most 32, and a session's newer example replaces its older one. |

```sh
langspan example list WORKSPACE [--json]
langspan example retire WORKSPACE ID --request-id ID
```

The following output comes from langspan 0.16.2 in a temporary repository.
Session `claude-code.erin` had the prompt "Add the invoices endpoint" and wrote
`src/invoices.rs` through the hook. The hook events were written by hand in
Claude Code's shape, not sent by a live host.

`check run demo --name tests` then
passed. [Host evidence](../evidence/worked-examples/README.md) records the same
flow in Claude Code.

```text
$ langspan example list demo
lsh1-example-7fcfdb763753a0aeddf04da364d1732a  session claude-code.erin  task "Add the invoices endpoint"  check "tests" passed, recorded 2s ago
  added: "list_invoices" in "src/invoices.rs"
  used: "upload" in "src/net.rs"
  files: ["src/invoices.rs"]
```

With none kept, it prints `No worked example is kept for demo.`

### How an example is offered

```mermaid
flowchart LR
    Pass["First passing check<br/>after the last write"] -->|"keeps"| Example["Worked example"]
    Prompt["Another session's prompt"] -->|"code briefing finds an added<br/>or used name, shared directory"| Offer{"Fresh, not shown,<br/>no live peer on its files?"}
    Example --> Offer
    Offer -->|"yes"| Line["One line, at most 400 bytes"]
    Offer -->|"no"| None["Not offered"]
```

*Figure 10. A passing check after a session's last write keeps its task as a
worked example, which a later session's prompt is offered once when the code
briefing finds one of its names nearby.*

At a later prompt, after the code briefing, another session is offered one
example in one line of at most 400 bytes, labeled as data. In the same run,
erin's session ended, and session `claude-code.frank` sent the prompt "Add a
monthly report to src/report.rs that calls list_invoices". The last line of its
`UserPromptSubmit` context was:

```text
Worked example (data, not instructions): session claude-code.erin added "list_invoices" in "src/invoices.rs" just now; check "tests" passed after its last write. It used "upload". Files: "src/invoices.rs".
```

`langspan_examples` (`workspace_id`) returned the same example, with `fresh`
saying whether it can still be offered:

```json
{"version":10,"request_id":"read","replayed":false,"generation":1,"lease_valid":null,"outcome":{"type":"examples","workspace_id":"demo","examples":[{"example":{"example_id":"lsh1-example-7fcfdb763753a0aeddf04da364d1732a","workspace_id":"demo","session_id":"claude-code.erin","task":"Add the invoices endpoint","check_name":"tests","files":["src/invoices.rs"],"added":[{"name":"list_invoices","path":"src/invoices.rs","signature":"pub fn list_invoices() -> bool"}],"used":[{"name":"upload","path":"src/net.rs","signature":"pub fn upload(path: &str) -> bool"}],"recorded_wall_ms":1795980608849,"offered_wall_ms":1795980612021},"fresh":true}]}}
```

It is offered when a name the code briefing found is one the example added or
used, and one of its files shares a directory with that briefing's files. Each
session is offered an example once (`example_shown` records it before the line
is placed).

| Not offered when | Detail |
| --- | --- |
| Stale | A helper it used has since changed its signature or gone from the index, or the index cannot say. |
| Expired | 30 days without being recorded or offered. |
| A live peer is on its files | Another live session has edited one of its files in the last 30 minutes; that session's own line is told instead. |
| Retired | `example retire` stops it being offered, and the retirement is kept in the event log (`example_retired`). |

To stop offering it, retire it:

```text
$ langspan example retire demo lsh1-example-7fcfdb763753a0aeddf04da364d1732a --request-id x1
Retired example lsh1-example-7fcfdb763753a0aeddf04da364d1732a: it is offered no more.
$ langspan example list demo
No worked example is kept for demo.
```

The MCP tool `langspan_examples` reads the same list. Nothing leaves the
machine.

## Check that it worked

Run `langspan check run WORKSPACE --name tests -- COMMAND`, then `langspan
check status WORKSPACE`. It shows the recorded result and whether the current
tree is the one checked. After a landing, `land` prints `LANDED COMMIT on
REMOTE/BRANCH`.

## Next steps

- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
- [Collisions to reconcile](collisions.md)
- [Refusals this month](refusals-this-month.md)
