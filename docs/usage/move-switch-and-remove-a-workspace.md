# Move, switch and remove a workspace

**For:** owners who moved a checkout, replaced a broken clone or want a
workspace out of LangSpan.
**Covers:** `workspace list`, `workspace move` (with `--switch`) and
`workspace remove`, the refusals each can give, and how symbolic links behave.
**Before you start:** a registered workspace and a running coordinator. These
are owner commands of the CLI only; no MCP tool moves or removes a workspace
([ADR 0025](../adr/0025-distribution-lifecycle-and-store-beyond-the-first-release.md)).

## List and move

```sh
langspan workspace list
mv /path/to/src/app /path/to/work/app
langspan workspace move app /path/to/work/app --request-id ws-move-1
```

```text
Workspace app now at /path/to/work/app. Kept: 6 notes, 2 pending messages, 14 check records, 3 landings.
Project hooks name the old root; rerun:
  langspan hooks install claude-code --workspace 'app' --root '/path/to/work/app' --state-dir '…' --apply
```

```mermaid
flowchart LR
    Owner["Owner"] -->|"mv checkout"| New["New root"]
    Owner -->|"workspace move ID NEW_ROOT"| Daemon["Coordinator"]
    Daemon -->|"checks, then records the move"| ID["Same workspace ID"]
    ID -->|"keeps"| Kept["Notes, messages, checks, landings"]
    Daemon -->|"prints"| Hooks["hooks install commands to rerun"]
```

*Figure 1. `workspace move` points the same workspace ID at the new root and
keeps its records.*

`workspace list [--after ID] [--json]` shows every workspace with its root and
whether it exists, its current sessions, notes, pending messages, check
records, and whether its automatic check and remote sharing are on. It answers
a page at a time, in workspace ID order: at most 100 workspaces, and fewer when
long roots would not fit one frame. When more remain, the page ends with
`More: langspan workspace list --after ID` (`next` in the JSON); run that for
the next page. A cursor whose workspace was removed since still continues after
it.

## Move or switch

`workspace move ID NEW_ROOT` is for a checkout you moved: the old root must be
gone and NEW_ROOT must be the top of a Git checkout.

With `--switch`, the old root still exists and NEW_ROOT is another checkout of
the same repository (its object database holds the old root's `HEAD` commit),
for example a fresh clone that replaces a broken one. The old root then stops
being coordinated under the ID.

| Aspect | Detail |
| --- | --- |
| Kept | The ID, notes, pending messages, check records, landings, the automatic check and the remote setting. |
| Canceled | An automatic check waiting or running in the old root; the next writes in NEW_ROOT are checked there. |
| Dropped | File versions sessions read under the old root, so a session's next edit of an existing file has an unknown base until it reads it again. |
| Restarted | The next scan and the source index start again from NEW_ROOT. |
| User-level hooks | Need nothing: an event from NEW_ROOT joins the moved ID. |
| Project-level hooks | Name their root in the host's configuration, which the command does not edit; it prints the `hooks install` commands to rerun for the hosts whose project hooks name this workspace. |

A refused move changes nothing and says which check failed.

| Refusal | Meaning |
| --- | --- |
| `not_checkout_top` | NEW_ROOT is not the top of a Git checkout. |
| `old_root_exists` | The old root still exists; use `--switch` only if NEW_ROOT is another checkout you mean to leave it for. |
| `old_root_missing` | `--switch` with an old root that no longer exists; for a checkout that was moved, run without `--switch`. |
| `root_derived_id` | `--switch` with the ID user-level hooks derived from the old root, since new sessions there would claim it again. Move or delete the old checkout and run the move without `--switch`, or register NEW_ROOT with `workspace add`. |
| `different_repository` | NEW_ROOT's object database lacks the old root's `HEAD` commit. |
| `workspace_conflict` | NEW_ROOT is registered already or overlaps another workspace. |

### A linked worktree that replaces a deleted one

It needs no move. When a hook registers an ID whose root no longer exists, from
the top of a checkout that shares the repository's Git directory, the
coordinator records the move itself (`workspace_moved`), as long as no
admission or landing is current there.

A new clone, or a main checkout moved with its `.git` directory, is still
refused as `workspace_conflict` until you run `workspace move`. The dashboard's
**Hooks turned away** card, the Value page's coordination section and
`langspan doctor`, run in that checkout, say which checkout was refused and
give the command.

### Symbolic links

A checkout reached through a symbolic link is the same checkout. LangSpan
compares a registered root with the root Git reports by resolving links and
checking that both name the same directory (same device and inode).

| Situation | Result |
| --- | --- |
| You move a checkout and leave a link at its old path | The workspace keeps scanning, and sessions started through the link join it, under the registered path. |
| The link leads to a checkout of another repository (one without the commit the last scan saw) | The scan stops with `Git identity changed`. |
| `workspace move ID NEW_ROOT` to the link's target | Succeeds without `--switch` and records NEW_ROOT. |
| The old root is a link to a different directory | `old_root_exists` names the directory it leads to; use `--switch` only if that is another checkout you mean to leave. |
| The checkout a registered link leads to is registered, or receives a moved workspace, under another ID | Refused. Its linked worktrees still can, at their resolved paths: register a new one under the checkout's new place, or move one registered under the old root to its resolved path. |
| The workspace at the link holds an admission while you register such a worktree | Refused with `workspace_in_use`; complete the admission or wait for it to expire. |
| A registered root becomes a link to another registered workspace's checkout | Both workspaces refuse admission until you move or remove one of them. |

## Remove

`workspace remove ID` is a dry run that lists what would end: sessions,
intents, notes, pending messages and the automatic check. `workspace remove ID
--apply --request-id ID` takes the workspace out of `status`,
`workspace list`, briefings and the dashboard; `langspan events` keeps its
history. A hook event from that root later registers it again, empty.

`workspace prune` lists every workspace whose folder no longer exists, and
`workspace prune --apply` removes them all the same way. A folder on a disk
that is not connected counts as gone, so read the list first.

## When moving and removing are refused

| Refusal | Cause and what to do |
| --- | --- |
| `workspace_busy` | A session holds an admission there, or a landing holds or waits for its push turn. Wait until it ends. |
| `remote_sharing_on` | Remote sharing is on. Run `langspan remote disable ID` first, so the published ref is removed, and wait until that ref is gone (`langspan doctor` shows its progress): the daemon removes it through the old checkout's remote. |

A refusal is recorded under its request ID; retry with a new one.

## Check that it worked

`langspan workspace list` shows the ID at its new root as existing, or no
longer shows a removed workspace. After a move, rerun any `hooks install`
command it printed.

## Next steps

- [Set up in one command](set-up-in-one-command.md)
- [Retries and recovery](retries-and-recovery.md)
