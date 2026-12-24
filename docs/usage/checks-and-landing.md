# Checks and landing

**For:** developers who want a recorded check of an exact tree before
branches or commits reach the team's integration branch.
**Covers:** `check run`, `check status` and `land`; the check a repository
declares for its integration branch;
how an agent's push to the default branch is routed; automatic checks after
a session's writes; and flaky tests.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)) and a registered
workspace.

## Check a tree

| Command | What it does |
| --- | --- |
| `check run` | Records its command and result with a Git-tree ID, including tracked files and untracked files that Git does not ignore. Different before-and-after trees or an unfinished command produce an inconclusive result. |
| `check status` | Compares the recorded tree with the current one. |

Check commands run with your environment; environment identity and ignored
files are outside the record. A check's recorded command line is redacted like
its output: a `--token` value or a key-shaped argument is stored and shown as
`[redacted]`, while the check's name and program stay readable. Prefer passing
secrets through the environment, which is never recorded.

## Landing by itself

After the yes to `langspan setup`, landing is on in every repository where
agents work: each agent works in a folder of its own, what it commits goes into
one line, is checked together with what else waits, and is pushed to the main
branch when it passes. Before the first check and push in a repository LangSpan
asks you once more.

| Command | What it does |
| --- | --- |
| `langspan line off` | Turns it off for this repository. It stays off after updates, restarts and another setup. |
| `langspan line on` | Turns it on again, and asks for your yes to the check and the push if it is missing. |

Only a person can run these two, in a terminal of their own.

Nothing reaches the main branch without a check. While `.langspan/land.json` is
missing, commits wait on the line and the agent asks you once which command
checks the project. If the repository already shows one, such as `cargo test`,
the agent proposes it. The commit that adds the file is itself checked with the
command it names.

### Your yes, once per repository

LangSpan runs no command from `land.json` and pushes nothing until you agree to
exactly four things: the repository, the remote with its address, the branch and
the check.

```text
Push to main of https://github.com/you/shop.git?
Check before each push: npm test
Repository: /Users/you/work/shop
From then on, finished work that passes goes there by itself.
```

| Where you are asked | How |
| --- | --- |
| `langspan setup`, run in the repository | The question is part of the plan, and your yes to the plan covers it. |
| Your agent's tool | The agent calls `langspan_ask_to_land`. LangSpan writes the question and your tool shows it in its own dialog. The agent can't word or answer it. With approvals set to never, Codex shows no dialog and declines by itself; that doesn't count as your answer. The dialog works in Claude Code, Codex and Grok Build. Antigravity 1.5.25 cancels the question without showing it, so use the terminal there. |
| A terminal of your own | `langspan line on` asks. This always works, also where your tool shows no dialog. |

- If the remote's address, the branch or the check changes, the yes no longer
  counts and you are asked again. LangSpan compares them before the check and
  once more right before the push, and pushes to the address you saw. So your
  pre-push hook gets that address as its first word, and settings under the
  remote's name, such as its own proxy or `receivepack`, don't apply.
- The commit that changes the check is still checked with the command you agreed
  to. What comes after it waits for your new yes.
- Your last answer counts. After a no, nothing goes out and no agent asks again.
  `langspan line on` brings the question back.
- The question is never shortened. If it doesn't fit your tool's dialog, you get
  the terminal command, which shows all of it.
- LangSpan pushes to a path or to an `https`, `http` or `ssh` address, such as
  `git@github.com:you/shop.git`. It refuses an address it can't take apart.
- `langspan land` and `commit --shared` follow the same yes. Without it `land`
  refuses, and `commit --shared` commits without running the check and says so.
  In a repository without a remote there is nothing to agree to; run the check in
  a Git pre-commit hook there.

A repository without a remote or without a commit is left alone. If landing
can't start for another reason, such as submodules or a signing key that is
locked, the agent tells you once.

## Land your own commits under the repository's gate

Run `langspan land COMMIT...` in the checkout, oldest first, with the commits
`langspan commit --mine` printed. The repository declares the branch and the
check once, in a committed `.langspan/land.json`:

```json
{"version": 1, "onto": "main", "gate": ["sh", "scripts/land-gate.sh", "tier1"],
 "policy": ["tools/gate-checks", "rust-toolchain.toml", ".config"], "timeout_s": 60}
```

| Key | Meaning |
| --- | --- |
| `version` | `1`. |
| `onto` | The integration branch. |
| `gate` | The check's command, as a list of words. No shell. |
| `policy` | Optional: paths from the repository's top, besides `.langspan/` and the check script's own directory, that the check reads from the branch's copy, at most 63. |
| `remote` | Optional; default `origin`. |
| `timeout_s` | Optional; default 1800, at most 3600. |
| Any other key | Refused by name, so a mistyped `gate` never looks like no check. |

Without that file nothing lands, and `land` says which check it would propose.

```mermaid
flowchart LR
    Commits["Your commits"] -->|"applied in Git's<br/>object store"| Onto["Newest state of<br/>the branch"]
    Onto --> Gate["Check in its own<br/>checkout of the result"]
    Gate -->|"passes"| Push["Push without force"]
    Gate -->|"fails"| Fail["Off the line, with<br/>the check's last lines"]
    Push -->|"branch moved"| Onto
```

*Figure 1. `land` checks exactly the commits it pushes, and never forces.*

| What happens | What `land` does |
| --- | --- |
| Another landing is at work | Waits for it. Commits that wait together are checked together. |
| The check fails | Finds the commit that breaks it, takes only that one out and lands the rest. |
| A commit clashes with the branch | Names the files and pushes nothing of it. Repair, commit, land again. |
| The branch moved during the check | Applies the commits again and runs the check again. |
| The branch itself fails its check | Lands nothing and says so. |
| The disk is almost full | The check does not start. No commit is blamed. |
| The remote accepts only pull requests | Pushes nothing, says so and names `gh pr create`. |

Exit code 0 means that every named commit is on the branch. With exit code 1
some did not land, and the answer says which and why. Your checkout, your index
and your branch are not changed. A landing that was killed can be run again:
nothing lands twice.

> **Test the current directory, never the script's own.** The check runs in a
> clean checkout of exactly the commits being landed, and that is its current
> directory. The script itself comes from a separate checkout of the branch it
> lands onto, so a commit can't change its own check, and `$0` points there.
> That policy checkout holds only `.langspan/`, the check script's own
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
> `$LANGSPAN_GATE_POLICY` names the policy checkout, and `$LANGSPAN_GATE_BASE`
> the state of the branch under the commits.

LangSpan uses one checkout for every check of a repository. It discards tracked
edits and removes untracked and ignored files there before each run, so keep
reusable build output outside it. A check that needs a file Git ignores must
fail when that file is missing; one that skips passes without checking
anything. `commit --shared` runs the same check, on top of your `HEAD`. After a check that passed,
`langspan line land` names the files the check changed or added that Git neither
holds nor ignores.

## An agent's push to the default branch

An agent's `git push` that would update the remote's default branch (the branch
`REMOTE/HEAD` names) does not go out. Git's `pre-push` hook refuses it, every
time, with the landing command to run instead:

```text
LangSpan: push routed to landing. Run `langspan land COMMIT...` with your commits, oldest first. ...
```

```mermaid
flowchart LR
    Push["git push"] -->|"pre-push hook"| Refs["The refs Git<br/>is about to update"]
    Refs -->|"nothing to refuse,<br/>or a person's push"| Pass["Goes out"]
    Refs -->|"an agent's, to the<br/>default branch"| Routed["Refused: run land instead"]
    Refs -->|"an agent's, deletes<br/>or overwrites"| Refused["Refused, saying why"]
```

*Figure 2. Git tells LangSpan which refs a push would update, just before it
sends anything. Only an agent's push is ever refused.*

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
syntax and input limits.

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

*Figure 3. After a session's writes, the daemon waits for the workspace's
sessions to pause, checks the exact working tree, restarts on a newer tree,
and tells the sessions the result once.*

After a session writes files and reaches the end of a tool batch (Claude
Code's `PostToolBatch`) or of its reply (`Stop` on Claude Code and Codex), the
daemon runs the command. The hook never waits for it. Antigravity has no
such event hooked, so its sessions start no automatic check.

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

*Figure 4. When a session's writes change an exported name other files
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
never learned, so there is nothing to forget.

Only test names are kept, in the local event log; no output, and nothing is
published. Names are read from at most 4 MiB of output (at most 100 names and
10 KiB per run); a runner LangSpan does not recognize teaches nothing.

## Check that it worked

Run `langspan check run WORKSPACE --name tests -- COMMAND`, then `langspan
check status WORKSPACE`. It shows the recorded result and whether the current
tree is the one checked. After a landing, `land` prints `COMMIT is on
BRANCH.` for each commit.

## Next steps

- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
