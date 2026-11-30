# Try the coordination loop with the CLI

**For:** developers who want to see admission, conflict, reservation and
briefing work without an agent.
**Covers:** a standalone coordinator with two logical sessions, an overlapping
request, a reserved number, and how to read `status` and `changes`.
**Before you start:** a release build at `./target/release/langspan`
([build from source](build-from-source.md)). For a one-command version through
the hook, run
[`langspan demo`](set-up-in-one-command.md#see-a-refusal-without-an-agent).

## Start a coordinator of its own

This standalone example uses a fresh state directory, so its demo workspace
cannot collide with an existing hook setup. In a new terminal at the LangSpan
repository root, create the private directory, note its printed path, and run a
separate coordinator:

```sh
LANGSPAN_DEMO_STATE="$(mktemp -d)"
printf '%s\n' "$LANGSPAN_DEMO_STATE"
./target/release/langspan daemon --state-dir "$LANGSPAN_DEMO_STATE"
```

## Register two sessions

In another terminal at the same repository root, set `LANGSPAN_STATE_DIR` to the
path printed above, then register two logical sessions:

```sh
export LANGSPAN_STATE_DIR=/path/printed/by/the/first/terminal
./target/release/langspan workspace add demo "$PWD" --request-id workspace-1
./target/release/langspan session start alice demo --request-id alice-session-1
./target/release/langspan session start bob demo --request-id bob-session-1
./target/release/langspan intent set alice src/lib.rs --summary "Review shared operations" --request-id alice-intent-1
./target/release/langspan status
./target/release/langspan brief bob --request-id bob-brief-demo-1
```

## Request an overlapping file, then unrelated work

```sh
./target/release/langspan admit alice src/lib.rs --ttl-ms 60000 --request-id alice-edit-1
./target/release/langspan admit bob src/lib.rs --ttl-ms 60000 --request-id bob-edit-1
# The second request reports a conflict and exits with code 2.

./target/release/langspan admit bob src/main.rs --ttl-ms 60000 --request-id bob-other-1
# The unrelated file can be admitted.

./target/release/langspan complete alice alice-edit-1 --request-id alice-complete-1
./target/release/langspan complete bob bob-other-1 --request-id bob-other-complete-1
./target/release/langspan admit bob src/lib.rs --ttl-ms 60000 --request-id bob-edit-2
./target/release/langspan complete bob bob-edit-2 --request-id bob-complete-2
./target/release/langspan events --after 0 --limit 20 --json
./target/release/langspan changes demo --after 0 --limit 20 --json
```

```mermaid
sequenceDiagram
    participant A as alice
    participant C as Coordinator
    participant B as bob
    A->>C: admit src/lib.rs
    C-->>A: admitted
    B->>C: admit src/lib.rs
    C-->>B: conflict, exit code 2
    B->>C: admit src/main.rs
    C-->>B: admitted
    A->>C: complete alice-edit-1
    B->>C: admit src/lib.rs
    C-->>B: admitted
```

*Figure 1. bob's request for `src/lib.rs` conflicts while alice holds it, the
unrelated `src/main.rs` is admitted, and `src/lib.rs` is admitted once alice
completes.*

Run admission and completion within their requested lifetime. Use a fresh
request ID for a new attempt after a conflict. If repeating the example against
an existing state directory, use fresh demo identities rather than expecting
historical receipts to become new work.

## Reserve a number

Reserve a number before writing it, such as the next ADR
([ADR 0044](../adr/0044-reserved-numbers.md)). `AFTER` is the highest number
you see in your checkout; each session gets one no other session of the
repository is given, and bob's briefing names alice's claim:

```sh
./target/release/langspan reserve alice adr 39 --request-id alice-reserve-1
# Reserved adr 40 for session alice.
./target/release/langspan reserve bob adr 39 --request-id bob-reserve-1
# Reserved adr 41 for session bob. Also held: adr 40 by session alice.
./target/release/langspan brief bob --request-id bob-brief-demo-2
```

These commands coordinate logical participants; they do not edit the files or
launch agents. Stop the demo coordinator with Ctrl+C when finished.

## Read the state

`status` shows what matters now, in one answer however long the coordinator has
run: workspaces, sessions that hold an open admission, were active in the last
hour, are seen alive or have just registered, and the admissions still open.
Completed, expired and invalidated admissions are counted per session in the
`summary` (`closed_admissions`), not listed.

If the current state is still too large for one 64 KiB answer, the summary
names what it left out (`omitted`, `omitted_sessions`, `omitted_open`) and
`status` never fails for its size.

| Part | Kept or left out |
| --- | --- |
| Links, turns and the workspaces of the sessions and admissions shown | Stay. |
| A workspace nothing shown refers to, such as an old worktree registered once | Goes (`langspan workspace list` pages every one). |
| An automatic check | Left out only when its command alone is near a frame. |
| Open admissions, then the sessions that held them | Newest kept; they go only when they alone are larger than a frame. |

LangSpan's own commands that decide from one of these parts (`land`
recognising a retried landing, `doctor` judging a workspace's scan,
`auto-check`, `check evidence`) read it complete when the view left it out.

### Read every record

To read every record, history included, page through it:

```sh
./target/release/langspan status --all --json
# Each page's outcome holds `records` and `next`; pass `next` back for the following page.
./target/release/langspan status --all --after 'lease:0:alice-edit-1' --json
```

Each record is `{"kind": ..., "key": ..., ...}` with the record's state-map key.

| Case | What you get |
| --- | --- |
| A record larger than a page (an entry at its limits, such as a session's 128 known file versions with long paths) | `{"kind": "part", "text": ..., "offset": ..., "last": ...}` records instead: the `text` of its parts, joined in order, is that record's JSON. A part at offset 0 starts the record again, because it changed while it was being read. |
| The cursor | Opaque: pass back only a `next` value. |
| A record changed between pages | Read as it is when its page is answered. |

MCP's `langspan_status` takes the same `all` and `after` arguments.

### Read the changes

`changes` reads persisted file and local-branch observations, with scan
freshness information. A disk change is unattributed; related operation IDs are
a correlation, not proof of authorship. Initial baselines and incomplete scans
are kept distinct from newly observed changes.

Process registration alone is not proof a process is alive; Linux process
observation is available through `session attach-pid SESSION PID --request-id
ID`.

## Check that it worked

The second `admit` of `src/lib.rs` exits with code 2 and reports a conflict,
`bob-other-1` is admitted, and the last `brief` names alice's reserved `adr 40`.

## Next steps

- [Set up in one command](set-up-in-one-command.md)
- [Collisions](collisions.md)
- [Retries and recovery](retries-and-recovery.md)
