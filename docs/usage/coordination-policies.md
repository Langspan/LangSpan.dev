# Coordination policies

**For:** developers who want to know what LangSpan does in each coordination
case, and to choose between refusing and waiting for a current holder.
**Covers:** the policy table, the rename hold, `langspan policy set`, how a
wait works and the events it records.
**Before you start:** a registered workspace
([set up in one command](set-up-in-one-command.md)).

## The policy table

Each kind of coordination case has one policy
([ADR 0036](../adr/0036-coordination-policies.md)). `langspan policy WORKSPACE`
prints the table in effect, `--json` prints it as rows, and the MCP tool
`langspan_policy` reads it:

| Case | Policy | Configurable |
| --- | --- | --- |
| `advisory`: briefings, peer notices, interface notices, break alerts, remote awareness | Advisory: informs, never holds a write | No |
| `conflict`: another session holds the file, an overlapping region or an exported symbol the file directly imports and uses | `refuse` (default) or `wait` | Yes, and the wait's bound |
| `stale_base`: the file changed after this session last read it | Refuse | No |
| `unread_lines`: the edit would change lines another live session wrote, unread | Refuse | No |
| `commit_held`: a commit would take another live session's changes | Refuse | No |
| `landing_not_ready`: `land` without passing evidence on the exact tree (exit code 6) | Refuse | No |

## The rename hold

One more pause is not in the table yet: a rename held once
([issue #213](https://github.com/Langspan/LangSpan.dev/issues/213),
[ADR 0042](../adr/0042-semantic-layer.md)). It is not configurable.

```mermaid
flowchart LR
    Write["Claude Code or Codex write<br/>renames or removes an exported name"] -->|"asks"| Callers{"Another worktree has<br/>uncommitted files naming it?"}
    Callers -->|"yes, first time"| Held["Refused once:<br/>LangSpan: rename held once."]
    Callers -->|"no, or no answer"| Admit["Admission as usual"]
    Held -->|"the write is repeated"| Admit
```

*Figure 1. A rename or removal of an exported name that another worktree's
uncommitted files still mention is refused once; the repeated write goes on
to admission.*

| Aspect | Detail |
| --- | --- |
| What triggers it | A Claude Code or Codex write that renames or removes an exported name, while another worktree of the repository has uncommitted files that mention it. Deleting a file with Codex's `*** Delete File:` removes every name in it. |
| The reply | "LangSpan: rename held once.", with diagnostic coverage `held_rename`. It names the worktree, its live sessions and the files, matched by name. It suggests keeping the old name as a forwarding alias calling the new one until those callers move. |
| How often | Once per session, file and name. The marks are under `STATE/rename-held/` and are removed after a day. |
| No callers, or no answer | When there are no such callers, or the index or coordinator cannot answer, the write goes on to admission as usual, with a note in the diagnostic. |

If your agent starts a new session on each run, repeat the identical write in
the same workspace within 24 hours. LangSpan checks the latest warning for
those targets against their original contents and the current callers. If
they match, the hook records the warning's request ID and checks ownership
and source versions as usual. A changed proposal, target or caller can trigger
a fresh hold. Replaying the original tool call returns its saved refusal.
The hook keeps continuation marks under `STATE/rename-continuations/` and
original replies under `STATE/rename-receipts/`. It removes a reply, and a
temporary file left beside a reply, after a day. Each pass reads at most
10,000 entries.

In TypeScript, removing `export` from a function pauses the write if an
uncommitted caller in another worktree still uses it. Deleting the exported
function also triggers the hold when a private function in a namespace
keeps the same name.

Making a Rust item private can also pause a write. A caller in the defining
module or its children can still use the item. A caller outside that module
can trigger the hold. The hook matches the definition's name and kind and
checks inline modules, conventional Rust module paths and literal `#[path]`
declarations. It matches references by name and does not expand macros.

The coordinator checks Git only when the peer index has an uncommitted
caller. If the caller changed again, the coordinator reads its current code
to see whether it still mentions the name. Committing or reverting the
caller, or removing its worktree, clears that reason for a hold immediately.

## Set the policy for a current holder

Only the policy for a current holder can be set, per workspace:

```sh
langspan policy set WORKSPACE conflict wait --wait-ms 1000 --request-id policy-1
langspan policy set WORKSPACE conflict refuse --request-id policy-2
```

| Option or case | Effect |
| --- | --- |
| `--wait-ms` | 0 to 2,000. `wait` without it waits up to 2,000 ms, and 0 is `refuse`. |
| Any case other than `conflict` | `policy set` fails, naming the case and saying it is fixed. |
| Scope | Local to this coordinator. The setting survives restarts and goes with the workspace when it is removed. |

## How a wait works

With `wait`, an edit of a file another session holds now waits for that
holder instead of being refused at once. A write of a file nobody holds never
waits.

```mermaid
sequenceDiagram
    participant H as Hook
    participant C as Coordinator
    loop every 20 ms, until the bound or half the hook's budget
        H->>C: has the holder's admission ended?
    end
    alt holder still there
        C-->>H: conflict refusal, with the time waited
    else holder gone, file changed or unreadable
        H-->>H: stale-source refusal, once
    else holder gone, files unchanged
        H->>C: asks again, with every usual check
        C-->>H: admitted
    end
```

*Figure 2. A waiting edit polls the coordinator until its holder ends or the
wait's bound; only a holder that ended with the file unchanged leads to an
admission.*

| Step | What happens |
| --- | --- |
| 1 | The hook asks the coordinator every 20 ms whether the holder's admission has ended. |
| 2 | The wait ends at the bound, or when half of the hook's remaining budget is left (about 750 ms at the default 1,500 ms budget), whichever is first. |
| 3 | A holder still there: the usual conflict refusal, which says how long the edit waited. |
| 4 | The holder gone: the hook compares each file with the version it saw before the wait. A changed file is refused as a stale source ("These files changed while this edit waited … for the session holding them."), naming the path and the holder. That refusal is given once: the retry is admitted. A file that can no longer be read (now a symlink, a directory or over 4 MiB) is refused the same way, naming the path and saying it can no longer be read: the version the edit was planned against is gone. |
| 5 | Files unchanged: the hook asks again, with every usual check, and the edit is admitted. |

When the holder writes the file, the wait ends in a stale-source refusal, not
an admission: the agent reads the file again instead of trying later. A wait
admits only when the holder's admission ends with the file unchanged: after a
refused permission prompt, a failed edit or the end of its turn. If the
coordinator stops answering during a wait, the hook gives no decision, as
when coordination is unavailable, and logs `wait_unavailable`.

## Events

`langspan events` records each wait and what followed each refusal:

```json
{"type":"write_waited","session_id":"codex.…","workspace_id":"app","paths":["src/api.rs"],"holder_session_id":"claude-code.…","waited_ms":600,"result":"admitted","at_ms":…,"generation":1}
{"type":"refusal_settled","session_id":"claude-code.…","workspace_id":"app","kind":"stale_base","paths":["src/api.rs"],"refused_at_ms":…,"outcome":"retried_admitted","ms_to_next_admitted":11800,"at_ms":…,"generation":1}
```

A refused wait is also a `write_refused` event of its kind.

| `write_waited` `result` | Meaning |
| --- | --- |
| `admitted` | The holder ended with the files unchanged, and the edit was admitted. |
| `refused_conflict` | The holder was still there at the end of the wait. |
| `refused_stale` | A file changed while the edit waited. |
| `refused_unread` | The edit would change lines another live session wrote, unread. |
| `refused_unreadable` | A file could no longer be read. Recorded as a `stale_base` refusal, and sent only to a client that names the `unreadable_waits` capability. |

A conflict, stale or unread-lines refusal is settled by the session's next
admitted tool write or its stop. A session keeps at most 8 unsettled
refusals, and a daemon restart leaves earlier ones unsettled. Whether the
agent asked its person is not inferred.

| `refusal_settled` `outcome` | Meaning |
| --- | --- |
| `retried_admitted` | The next admitted write names a refused path; `ms_to_next_admitted` gives the time. |
| `moved_on` | The next admitted write names other paths only. |
| `stopped` | The turn stopped or the session ended first. |

## Compare refuse and wait

`benchmarks/coordination/holder_wait.py` compares `refuse` with `wait` on the
`same-file-current-holder` scenario as two arms, `langspan_refuse` and
`langspan_wait`. It keeps every run in `runs.jsonl`. `--summarize DIR` prints
the stop rate, retries and elapsed time per arm, with sample sizes.

## Check that it worked

Run `langspan policy WORKSPACE`. The `conflict` row shows the policy you set
and, for `wait`, its bound.

## Next steps

- [Retries and recovery](retries-and-recovery.md)
- [Refusals this month](refusals-this-month.md)
- [Desktop notices](desktop-notices.md)
