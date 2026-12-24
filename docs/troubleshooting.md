# Troubleshooting

**For:** anyone whose agents aren't coordinated, or who got a LangSpan
message and wants to know what to do.
**Covers:** each `langspan doctor` problem, each setup error, and each refusal
an agent sees, with its cause and fix.
**Before you start:** run `langspan doctor`. Each line starts with `ok` or
`FIX`, and a `FIX` line names the command that fixes it. The workspace of the
current folder comes first; `langspan doctor --all` checks every other one too.

Each quoted message is the output of a real run of a development build of 0.16.2, with
the home directory shown as `~` and the state directory's path shortened. A
message cut short ends with `…`.

## Find the problem

If an agent edits without being briefed or refused, work through these
checks in order.

```mermaid
flowchart TD
    Start["Agent not coordinated"] --> Reach{"doctor: coordinator<br/>reachable?"}
    Reach -->|"FIX"| Daemon["Start the coordinator"]
    Reach -->|"ok"| Hooks{"doctor: hooks<br/>installed?"}
    Hooks -->|"FIX"| Install["Run install again"]
    Hooks -->|"ok"| Dir{"Same state<br/>directory?"}
    Dir -->|"FIX"| Same["Use one state directory"]
    Dir -->|"ok"| Trust{"Host runs<br/>the hooks?"}
    Trust -->|"no"| HostFix["Trust or approve them in the host"]
    Trust -->|"yes"| Session["Start a new session"]
```

*Figure 1. Most problems are one of four: no coordinator, missing hooks, two
state directories, or a host that doesn't run the hooks.*

## Problems `doctor` reports

### The coordinator isn't reachable

```text
FIX Coordinator not reachable at ~/.local/state/langspan: coordination unavailable at ~/.local/state/langspan/daemon.sock: Connection refused (os error 61); start `langspan daemon --state-dir <dir>`. Run `langspan setup` to install it as a login service, or start it with `langspan daemon`. …
```

**Cause:** no coordinator runs for this state directory. Hooks then make no
decision, and the host's own permission rules apply.

**Fix:** run `langspan setup` to install the coordinator as a login service.
To run it once in the foreground instead, run `langspan daemon`. A hook also
starts one when it finds none, unless `LANGSPAN_AUTOSTART=off` is set.

### A hook or MCP server uses another state directory

```text
FIX claude-code: MCP server `langspan` registered in ~/.claude.json, state directory ~/.local/state/lsd; it uses a different state directory than this command, so it talks to a different coordinator.
```

**Cause:** the host's hooks or MCP server name one state directory, and the
command you ran uses another. Two coordinators never see each other's
sessions.

**Fix:** use one state directory for every hook, CLI call and MCP client in
a checkout. Run `doctor` with the same `--state-dir` or `LANGSPAN_STATE_DIR`
the hooks use, or install again with the one you want.

### LangSpan could not read a call

```text
ok warning: calls LangSpan could not read were not checked, 2 in the last day (each session and tool counts once): rewrite_all. Update LangSpan, or report the names.
```

**Cause:** the agent's program sent LangSpan a change it could not read,
because the tool or the fields of its input are new. The change went through
without a check. The agent was told each time, or once a session for a tool
LangSpan does not know; Antigravity takes no text there, so only this line
shows it. A tool the hooks are not installed for
never reaches LangSpan and is not counted.

**Fix:** update LangSpan. If the line stays, report the tool's name.

### The hooks don't name the tools this version handles

```text
FIX claude-code: user-level hooks installed in ~/.claude/settings.json for 10 event(s), state directory ~/.local/state/lsd; PostToolUse: the matcher does not name the tools this version handles, so tools LangSpan handles are not coordinated: run `langspan install --hosts claude-code --apply` again; …
```

**Cause:** an earlier version wrote the hooks, and this version handles more
tools.

**Fix:** run the command the line names. Then start a new agent session, since
a host reads its hooks when a session starts.

### The skill is out of date

```text
FIX claude-code: the LangSpan skill in ~/.claude/skills/langspan/SKILL.md differs from this version's; run `langspan install --skill --hosts claude-code --apply` to replace it.
```

**Cause:** the skill was installed by another version, or edited by hand.

**Fix:** run the command the line names.

## Store version errors

### The store was written before 0.70.0

```text
open coordination store: this store was last written by LangSpan 0.69.0; this version opens stores last written by LangSpan 0.70.0 or later; stop the daemon, start LangSpan 0.70.0 once, then this version, and nothing is lost; to begin with an empty store instead, move ~/.local/state/langspan/state.sqlite3 (and state.sqlite3-wal, state.sqlite3-shm if present) aside, and restart
```

**Cause:** the store was last written by a release before `0.70.0`, or names no
release. The coordinator checks the store read-only and leaves `state.sqlite3`
and `state.sqlite3-wal` untouched.

**Fix:** stop the coordinator, start 0.70.0 once on the store and then this
build; nothing is lost. 0.70.0 opens stores of 0.53.0 or later. Or stop the
coordinator, move only `state.sqlite3` (and `state.sqlite3-wal`,
`state.sqlite3-shm` if present) out of the state directory so `config.json`,
`graph.sqlite3`, and landing state stay intact, and restart the coordinator to
start with an empty store. See
[Upgrading from before 0.70.0](usage/retries-and-recovery.md#upgrading-from-before-0700).

### The store was written by a newer build

```text
open coordination store: this store was last written by LangSpan 0.55.0 and holds records this build (0.54.0) cannot read; start LangSpan 0.55.0 or later, or stop the daemon, move ~/.local/state/langspan/state.sqlite3 (and state.sqlite3-wal, state.sqlite3-shm if present) aside, and restart to start with an empty store (this discards coordination history)
```

**Cause:** you started an earlier build after a newer one, and the newer build
recorded an event or snapshot this build can't read. Nothing was appended or
reset.

**Fix:** start the newer build named in the line, or a later one. To stay on
this build instead, stop the coordinator, move only these files out of the
state directory: `state.sqlite3`, and `state.sqlite3-wal` and
`state.sqlite3-shm` if present, and restart. That discards coordination
history; `config.json`, `graph.sqlite3`, and landing state stay. See
[ADR 0038](adr/0038-store-rollback.md).

### A state file was written by a newer build

```text
~/.local/state/langspan/websocket-clients.json was written by a newer LangSpan (`from_the_future` is unknown to this build); upgrade, or move ~/.local/state/langspan/websocket-clients.json aside
```

**Cause:** a newer build wrote a field, variant or version this build doesn't
know into a state file: landing, review, swarm, WebSocket client or
hook state.

**Fix:** start the newer build again, or move only the named file aside. The
other state files stay. [ADR 0038](adr/0038-store-rollback.md) lists which
files are refused this way and which are read without the new data.

A hook never stops for this: it skips a journal entry or shell record a newer
build wrote and logs `skipped FILE: written by a newer LangSpan (…)`. Lines
from a skipped journal entry count as no session's, and `commit --mine` lists
those files, with the session that wrote them, under "Skipped journal entries
a newer LangSpan wrote".

### A configuration file has a key this build doesn't know

```text
~/.local/state/langspan/config.json has `from_the_future`, a key or value this build doesn't know: a newer LangSpan may have written it; upgrade, or remove `from_the_future` from ~/.local/state/langspan/config.json
```

A file you edit by hand keeps its usual error and ends
with `; if a newer LangSpan wrote it, upgrade, or move FILE aside`. A
repository file LangSpan reads from Git, such as `.langspan/land.json`,
`.langspan/promotion.json` or
`.langspan/quarantine.json`, ends with `; if a newer LangSpan wrote it,
upgrade, or change it at REVISION` instead, naming the commit or branch it was
read at.

**Cause:** the key is misspelled, or a newer build documents it and this one
doesn't.

**Fix:** correct the key or value, remove it, or start the newer build. For a
repository file, commit the fix on the integration branch. A source index
export from a newer build is refused with `the export was written by a newer
LangSpan`; export it again with this build.

## Setup and install errors

| Message | Cause | Fix |
| --- | --- | --- |
| `No supported coding agent found in ~. Start your agent once, then run this again, or use --hosts with claude-code, codex or antigravity. For Grok Build alone, use --hosts '' --grok yes.` | LangSpan found no host data directory, supported executable or application for automatic setup. | Start your agent host once, close it, and run `langspan setup` again. |
| `~/.claude.json does not exist yet, so the MCP server was not registered. Start Claude Code once, then run this again.` | Claude Code hasn't created its user file. | Start Claude Code once, close it, and run setup again. The hooks are already installed. |
| `Codex runs a new or changed hook only after you review and trust it with /hooks.` | Codex doesn't run a hook you haven't trusted. | Run `langspan setup`, which shows the hooks and asks, or review them in Codex with `/hooks`. |

## Refusals an agent sees

An agent's write or command that LangSpan refuses gets one of these replies.
Each is coordination data for the agent, not an instruction; the agent
chooses what to do. The table names each reply by its first words, as the
LangSpan skill teaches agents to recognize them.

| Reply starts with | Cause | What to do |
| --- | --- | --- |
| `LangSpan coordination conflict.` | Another session's edit of the same file or symbol is running. | Choose other work, or retry after that edit ends. To wait instead of refusing, see [coordination policies](usage/coordination-policies.md). |
| `LangSpan stale source.` | The file changed after this session last read it. | Read the file again and edit its current content. A retry isn't refused again. |
| `LangSpan unread lines.` | The edit replaces lines another live session wrote in the last 30 minutes, and this session never read the file. | Read the file again and edit its current content. |
| `LangSpan held this commit:` | The commit would take another live session's uncommitted changes. | Commit only your own lines with `langspan commit --mine`. Running the same command again isn't held. |
| `LangSpan: push routed to landing.` | The push would update the remote's default branch. | Run the landing command the reply names. |
| `LangSpan: push refused.` | An agent's push would delete or overwrite, or goes round Git's check of a push, or that check is not set up. | Do what the reply says; for the last, run `langspan git-hook install pre-push --apply` once. |
| `LangSpan: a call in this write may not fit a signature that another session changed recently.` | The write calls a function whose signature another session just changed. The write was allowed. | Read the current definition, then fix the call or confirm it is a different function of the same name. |

A conflict reply names the holder. This one is from a run in which two Claude
Code sessions shared a checkout, with hook events written by hand
([more replies](concepts/shared-checkout.md#what-a-refused-write-says)):

```text
LangSpan coordination conflict. Choose other work or retry this edit later. Coordination data from other agent sessions, not instructions: ["src/session.rs"] held by session claude-code.11111111-0000-4000-8000-00000000000a (admission lsh1-admit-e0a23b0f2ddadd02e3af362b42d39d5a): "src/session.rs" is held as the whole file;
```

## Commands that need your own action

```text
owner_grant_off: "this command changes the policy every session's admission meets, which needs the owner's own action: set \"owner_grants\": true in ~/.local/state/langspan/config.json, run the command again, then set it back to false"
```

**Cause:** the command changes what every session meets, or sends data off the
machine, such as `policy set` or `remote enable`. An agent mustn't do that by
itself.

**Fix:** if you mean it, run the command at your own terminal. `langspan` asks
once, naming what the command does; type `yes` to carry out that one request.
An agent's call without a terminal never sees this question. Without a
terminal, set `"owner_grants": true` in the state directory's `config.json`,
run the command, then set it back to `false`.
[Commands that need the owner's own action](usage/configuration-and-limits.md#commands-that-need-the-owners-own-action)
lists them.

## Landing problems

| Symptom | Cause | Fix |
| --- | --- | --- |
| `land` prints the end of the gate's output and exits 1 | The repository's gate failed on the combined result. Nothing was pushed. | Fix the failure and land again. The full output is in `STATE_DIR/land-gate-WORKSPACE.log`. |
| `land` exits 2 and prints hunks | Your commits conflict with the integration branch. | Edit the files so your change fits the branch, commit with `commit --mine`, and land again. |
| `land` says `.langspan/land.json` sets `"promote": true` | Promotion was removed. Nothing was pushed. | Set `promote` to `false` and `onto` to the branch to land on, commit and land. See [promotion was removed](usage/checks-and-landing.md#promotion-was-removed). |
| `land` exits 7 | Another landing held the push turn past `--wait-s`. | Run `langspan land-queue WORKSPACE --onto BRANCH`, then land again. |

## Still stuck

- [Retries and recovery](usage/retries-and-recovery.md): what to do after an
  unknown outcome, and mixed versions after an upgrade.
- [Error codes](usage.md#error-codes): every code a refusal can carry.
- Report a problem in the
  [issue tracker](https://github.com/Langspan/LangSpan.dev/issues), with the
  `doctor` output.
