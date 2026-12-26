# Checks and landing

**For:** developers who want a check of an exact tree before
commits reach the team's integration branch.
**Covers:** `land`; the check a repository
declares for its integration branch; and
how an agent's push to the default branch is routed.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)) and a registered
workspace.

## Landing by itself

After you say yes to `langspan setup`, each agent gets its own folder.
Finished commits wait in one line per project. The next agent starts with
those commits, even if the project has no remote.

Without a remote, before you agree to the push, or while automatic landing
is off, LangSpan runs no landing check and pushes nothing. Run `langspan`
or `langspan status` in the project to see how many commits wait. To bring
them into your branch, run `langspan line land` in your own terminal in the
main checkout. If you committed changes while work waited, LangSpan tries to
apply the waiting commits on top of yours before Git fast-forwards to
`refs/langspan/line^1`. If edits block the update, save them first. If the
commits clash, the whole line stays in place for you to review and merge.
Bringing them in leaves automatic landing off. When nothing waits, the next
folder starts at the latest commit on your branch.

With automatic landing on and your agreement to the check and push,
LangSpan checks the waiting commits together and pushes them to the main
branch when they pass.

The folder is a small clone under LangSpan's state directory. It uses the
objects of your repository, and on APFS and Btrfs unchanged files take no extra
room. In Claude Code and Grok Build, LangSpan tells the agent its folder at
the start and makes it when the agent first goes there. In “accept edits”
mode, Claude Code asks you once before the agent uses Git in its folder,
while in auto mode Claude Code decides on its own.

A subagent gets a folder too, at its first write; one that only reads gets
none. Codex gets one once setup has
allowed its sandbox to write there.
Start Codex in your own checkout: started directly inside an agent's folder, it
cannot commit there, because its sandbox protects the `.git` where it starts.

A folder begins at the newest commit of the line. The agent is told which one,
and which files are not committed in your checkout, because they are not there. If somebody
deletes the folder of a session that still runs, it is made again.

A plain `git commit` is all an agent does. The coordinator sees the commit,
puts it on the line, and the agent hears the result with a later call. LangSpan
adds nothing to your Git hooks for this.
Claude Code and Codex ask the agent once to wait for its commit with
`langspan land COMMIT` in its folder while the check runs.
If the check is still running after 100 seconds, run the same command again.

When the line has moved on, the folder follows at the agent's next write or
shell command, if nothing in it is unfinished. Otherwise the folder stays, and
the agent is told that main has moved on and which of its open files others
changed.

When LangSpan can't make a folder after setup, agents take turns writing in
your checkout. The next agent hears who is writing and can go ahead when
that agent commits, finishes its answer or ends its session. LangSpan also
passes the turn on when the writer and its subagents have sent no hooks for
five minutes and have no open tool calls that LangSpan can see. The same
holds on a branch other than the one that lands. Commits on that branch stay
there.

A folder goes after its session ends, once everything in it is on the main
branch. Otherwise it stays for `retention_days`; what was committed there is
then kept as long again under `refs/langspan/left` in your repository.

Folders that LangSpan 0.71.0 made stay as they are, and nothing goes to the main
branch from them any more. An agent that writes in one is told which commits to
land with `langspan land` and which files are not committed. `langspan doctor`
names each one that still holds work.

At startup Codex also hears how to hand in work from your checkout. If it
cannot use a folder of its own, it makes one commit per finished piece and
runs `langspan land HEAD`. Its sandbox may ask you to allow each command.
With approvals set to never, a sandbox that protects Git cannot commit there.
Before you agree to landing for the project, the first hand-in tells Codex
what to ask you.

Only what an agent committed in its own folder goes there by itself. If it checks out,
merges or rebases a branch of yours, nothing goes to the main branch from that
folder, and the agent is told which commit stopped it. A `git cherry-pick` is
the way to send one of your commits on purpose.

| Command | What it does |
| --- | --- |
| `langspan line off` | Stops automatic checks and pushes for this repository. Agents keep their folders. It stays off after updates, restarts and another setup. |
| `langspan line off everywhere` | Turns it off on the whole machine, in new repositories too, and stays off the same way. |
| `langspan line on everywhere` | Ends that. A repository you turned off on its own stays off. |
| `langspan line on` | Turns it on again, and asks for your yes to the check and the push if it is missing. |

Only a person can run these, in a terminal of their own. No flag gives the yes:
you type the answer there, or give it in your tool's own dialog.

Your commit hooks run in the agent's folder. Hooks that need `node_modules`,
such as lefthook's, do nothing where it is missing, so the agent is told to
install the packages first. A commit made without them is held to the agreed
check only, which runs in a checkout of the line.

LangSpan checks every automatic push. While `.langspan/land.json` is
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
- The remote must be one repository. If it is fetched from one and pushed to
  another, LangSpan doesn't ask and lands nothing there.
- LangSpan pushes to a path or to an `https`, `http` or `ssh` address, such as
  `git@github.com:you/shop.git`. It refuses an address it can't take apart.
- `langspan land` and `commit --shared` follow the same yes. Without it `land`
  refuses, and `commit --shared` commits without running the check and says so.
  In a repository without a remote there is nothing to agree to; run the check in
  a Git pre-commit hook there.

Before the first commit, with submodules or with Git older than 2.45, agents
take turns writing in your checkout after setup. If landing can't start
for another reason, such as a locked signing key, the agent tells you once.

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
| The branch moved during the check, also if you took commits off it | Applies the commits again and runs the check again. What you took off doesn't come back. |
| A commit fails the check twice, or its check is killed or takes too long twice, and the branch before it passes | Takes that commit out, lands the others and sends its author one message, also after a restart or when the folder is gone. |
| The branch itself fails its check | Looks for a commit on the line that repairs it and lands that. If there is none, lands nothing, blames nobody and says so. The check runs again when the branch or the waiting commits change, or with `langspan line land`. |
| Two files in a commit differ only in upper and lower case, and this disk holds them as one | Takes that commit out like one that fails, names both files to its author and lands the others. |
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

## Check that it worked

After a landing, `land` prints `COMMIT is on
BRANCH.` for each commit.

## Next steps

- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
