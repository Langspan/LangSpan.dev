# Common tasks

**For:** developers who have LangSpan connected and want the steps for one
everyday task.
**Covers:** starting and stopping a swarm, committing your own lines,
landing, messaging another session, seeing what others are doing, looking up
a name, renaming it, and taking over an ended session's work.
**Before you start:** finish the [quickstart](quickstart.md). Commands that
take `WORKSPACE` need the workspace ID that `langspan status` prints.

Each task gives the common path. The linked guide has every option.

## Start a swarm from the command line

At the `langspan` prompt, enter `/swarm <goal>` with the task you want the agents to do.
From another terminal in the same checkout, run `langspan swarm attach` to open the panes.

To start one from a shell in your checkout instead, name the lead's host and
the other members' hosts:

```sh
langspan swarm start --lead claude-code --with codex
```

Each pane runs `claude-code`, `codex` or `antigravity`, up to four in all.
Give the task to the lead in its pane. The lead splits the work into tasks,
and the Swarm section of `langspan swarm view` lists them. From a shell, run
`langspan task list --session SESSION` with a member's session ID, which
`langspan status` lists.
[Start a swarm](usage/start-a-swarm.md) covers the requirements, layouts and
each host's limits as a lead.

## Return to or stop a swarm

Closing the outer terminal leaves the swarm running. To return to it, run:

```sh
langspan swarm attach
```

To stop it and close its agent panes, run `langspan swarm stop`. In the
terminal interface's Swarm section, press `X`, then `y`, for the same.

## Commit only your session's lines

1. See which uncommitted lines are yours:

   ```sh
   langspan status --mine
   ```

2. Commit them:

   ```sh
   langspan commit --mine -m "Log every login"
   ```

The output names the commit and what it left for other sessions:

```text
Committed this session's changes of 2 file(s) as 4d4ab73: src/login.rs, src/session.rs.
Left as they are, uncommitted: src/session.rs (claude-code.11111111-0000-4000-8000-00000000000a).
```

Run from an agent's shell, the session is the one running the command. From
a terminal, add `--session ID`.
[Commit your own lines](concepts/commit-mine.md) explains how hunks are
picked; [commits in a shared checkout](usage/commits-in-a-shared-checkout.md)
has every option.

## Land your commits on the integration branch

1. Commit `.langspan/land.json` once, naming the branch and the gate:

   ```json
   {"version": 1, "onto": "main", "gate": ["cargo", "test"]}
   ```

2. Land the commits `commit --mine` printed, oldest first:

   ```sh
   langspan land 4d4ab73
   ```

`land` replays the commits onto the newest tip, runs the gate on exactly that
result, and pushes only if it passes. A landing prints a line that starts
with `LANDED`. [Land on the integration branch](concepts/land-and-promote.md)
explains the gate and the push turn; [checks and landing](usage/checks-and-landing.md)
has every option and exit code.

## Tell the sessions working on a file

To reach every session working on `src/session.rs` without naming one, run:

```sh
langspan message WORKSPACE "refresh now needs a deadline." src/session.rs --to-path --request-id m1
```

Each such session gets the message once, at its next briefing within 30
minutes. To see who received it, run
`langspan messages status WORKSPACE last`.
[Message delivery](concepts/message-delivery.md) shows a full run.

## See what other sessions are doing

| To see | Run |
| --- | --- |
| Every workspace, session and open hold | `langspan status` |
| What a session would be told now | `langspan brief SESSION --request-id ID` |
| What happened since your last session | `langspan recap WORKSPACE` |
| Watch sessions in the terminal | `langspan live` |
| Read a status snapshot in a script | `langspan status --json` |

`brief` and `recap` are peeks: they deliver no message.

## Find where a name is defined and what uses it

```sh
langspan graph symbol WORKSPACE refresh
```

```text
src/session.rs:1 function refresh (exported) — pub fn refresh(token: &str, deadline: Instant) -> Session
Matches are by name, not resolved uses. Index: 2 of 2 supported files at their current content.
```

To list where the name is mentioned, run `langspan graph references
WORKSPACE refresh`. To list what a file exports and which files mention it,
run `langspan graph impact WORKSPACE src/session.rs`. Matches are by name, not
resolved types; [look up symbols](usage/look-up-symbols-and-affected-files.md)
has every query.

## Rename a function and its calls

1. Preview the rename. Without `--apply`, nothing changes:

   ```sh
   langspan refactor rename WORKSPACE --symbol refresh --to renew
   ```

   ```text
   Rename refresh to renew (defined at src/session.rs:1): 2 line(s) in 2 file(s).
   --- a/src/login.rs
   +++ b/src/login.rs
   @@ -3,1 +3,1 @@
   -    refresh(user)
   +    renew(user)
   --- a/src/session.rs
   +++ b/src/session.rs
   @@ -1,1 +1,1 @@
   -pub fn refresh(token: &str, deadline: Instant) -> Session {
   +pub fn renew(token: &str, deadline: Instant) -> Session {
   Not changed (1), repository text shown as data:
     src/session.rs:2: not code: a comment or a string
   Dry run: nothing was changed. Add --apply --session ID to write it as that session's change.
   ```

2. Read the diff and the mentions left unchanged, then run the same command
   with `--apply --session ID`.

The rename is one admitted edit, so another session's overlapping edit is
refused while it runs.

## Make a held edit wait instead of being refused

By default, an edit of a file another session holds is refused at once. To
make it wait up to 1.5 seconds for the holder, run:

```sh
langspan policy set WORKSPACE conflict wait --wait-ms 1500 --request-id p1
```

This changes what every session meets, so it needs your own action as the
owner. Run it at your own terminal and type `yes` when `langspan` asks, to
confirm that one request. Without a terminal it refuses with `owner_grant_off`
until you set `"owner_grants": true` in the state directory's `config.json`;
set it back to `false` afterward. [Coordination policies](usage/coordination-policies.md)
explains each policy.

## Take over an ended session's work

If a briefing says an ended session left uncommitted work and you continue
its task, run:

```sh
langspan adopt SESSION
```

`status --mine` and `commit --mine` then treat its lines as yours. Leave work
that isn't your task to its owner.
[Take over an ended session's work](usage/commits-in-a-shared-checkout.md#take-over-an-ended-sessions-uncommitted-work)
covers the details.

## Next

- [Troubleshooting](troubleshooting.md): `doctor` problems and refusals, each
  with its cause and fix.
- [Documentation index](README.md): every how-to guide.
