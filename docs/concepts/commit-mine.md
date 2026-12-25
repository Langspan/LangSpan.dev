# Commit your own lines

**For:** developers whose agents share one checkout and need each agent's
commit to hold only its own work.
**Covers:** how `langspan commit --mine` decides which hunks are the
session's, how it builds the commit, and what it leaves behind.
**Before you start:** read [when agents share a folder](shared-checkout.md).

## Why a plain commit isn't safe here

Sessions in one checkout share one Git index, and `git commit -a` takes whole
files. If two sessions changed one file, a plain commit takes both sessions'
lines. LangSpan records which session wrote which lines, so it can commit
only one session's.

```mermaid
flowchart LR
    Tree["Working tree<br/>A's and B's edits"] -->|"line journal"| Plan["commit --mine<br/>for session B"]
    Plan -->|"B's files and B's hunks"| Commit["New commit"]
    Plan -.->|"A's hunks stay"| Tree
    Plan -.->|"unknown hunks named"| Report["Output"]
```

*Figure 1. `langspan commit --mine` takes the session's own hunks into the
commit. Other sessions' changes stay uncommitted in the working tree.*

## Whose hunk is it

The hooks record the lines each session's writes added, by content, in a line
journal. At commit time each changed hunk gets one owner.

| Hunk owner | What `commit --mine` does |
| --- | --- |
| This session | Commits it. A file whose every change is the session's is committed whole. |
| Another session | Leaves it uncommitted and names that session. |
| No session (your editor, a script) | Leaves it uncommitted. To commit such a file, name it: `langspan commit --mine -m MESSAGE PATH`. |
| Mixed or unknown | Leaves that hunk out and names it with the reason. The rest is still committed. |

When Git joins two sessions' adjacent lines into one hunk, LangSpan splits
the hunk and commits only the session's lines. Lines are matched by content,
not position, so edits that shift each other's lines keep their owners.

## Check first, then commit

To see what a commit would take, run `langspan status --mine`. This output is
from the same run as [when agents share a folder](shared-checkout.md#what-a-refused-write-says)'s
examples: A changed line 1 of `src/session.rs`, and B changed line 2 and a
line of `src/login.rs`.

```text
Uncommitted changes of this session (claude-code.22222222-0000-4000-8000-00000000000b):
src/login.rs    mine            line 2 mine
src/session.rs  mixed           line 1 claude-code.11111111-0000-4000-8000-00000000000a, line 2 mine
1 changed file(s) hold other sessions' lines.
```

B then commits:

```sh
langspan commit --mine -m "Log every login"
```

```text
Committed this session's changes of 2 file(s) as 4d4ab73: src/login.rs, src/session.rs.
Left as they are, uncommitted: src/session.rs (claude-code.11111111-0000-4000-8000-00000000000a).
`langspan status --mine` lists which uncommitted lines are still this session's.
```

The commit holds one added line in each file. A's change to line 1 is still
in the working tree, uncommitted.

## How the commit is built

The commit never touches the shared index that other sessions see. LangSpan
builds it in a private index and moves the branch only if nobody else
committed meanwhile.

```mermaid
sequenceDiagram
    participant S as Session B
    participant L as langspan commit --mine
    participant G as Git
    S->>L: commit --mine -m "Log every login"
    L->>G: read HEAD and the working tree
    L->>L: pick B's hunks from the line journal
    L->>G: private index from HEAD, add B's hunks
    L->>G: run your Git hooks, write the commit
    L->>G: move the branch if HEAD hasn't moved
    L-->>S: commit ID, and what was left
```

*Figure 2. Nothing anyone else staged rides along, and a commit that landed
meanwhile is never overwritten.*

- The commit uses your Git identity and runs your `pre-commit`,
  `prepare-commit-msg` and `commit-msg` hooks. If a hook fails, nothing is
  committed and the error names the hook.
- If another commit landed meanwhile, the session's changes are planned again
  on top of it once. If that fails, the command refuses and nothing is lost.
- A commit that would remove lines another live session added recently is
  held once. Read the files again; if the removal is meant, run the same
  command again.

## Results and exit codes

| Result | Exit code | Meaning |
| --- | --- | --- |
| `committed` | 0 | Every change of the session is in the commit. |
| `partial` | 3 | Some hunks were left out and named; the rest is committed. |
| `refused` | 1 | Nothing was committed, for the reason printed. |

`--json` prints the same result with the commit, the paths and what was left.
The MCP tool `langspan_commit_mine` returns the same fields. For every option,
see [commits in a shared checkout](../usage/commits-in-a-shared-checkout.md).

## Next

- [Land on the integration branch](land-and-promote.md): put the commit on the integration
  branch behind a check.
- [Take over an ended session's work](../usage/commits-in-a-shared-checkout.md#take-over-an-ended-sessions-uncommitted-work)
