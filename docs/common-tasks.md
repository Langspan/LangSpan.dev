# Common tasks

**For:** developers who have LangSpan connected and want the steps for one
everyday task.
**Covers:** starting a team, committing your own lines,
landing, messaging another session, seeing what others are doing, looking up
a name, and taking over an ended session's work.
**Before you start:** finish the [quickstart](quickstart.md). Commands that
take `WORKSPACE` need the workspace ID that `langspan status` prints.

Each task gives the common path. The linked guide has every option.

## Start a team

In your checkout, tell your coding tool: "Start a team on this: fix the failing
parser test." Your conversation leads and starts the agents.
[Start a team](usage/start-a-team.md) says how in each tool.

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

2. Run `langspan line on` in a terminal of your own, once, unless you agreed
   during `langspan setup`. It shows the remote,
   the branch and the check, and asks for your yes.
3. In an own folder, a commit now lands by itself. In your checkout, land the
   commits `commit --mine` printed, oldest first:

   ```sh
   langspan land 4d4ab73
   ```

`land` applies the commits onto the newest state of the branch, runs the check
on exactly that result, and pushes only what passes. It says for each commit
whether it is on the branch.
[Land on the integration branch](concepts/land-and-promote.md) explains it;
[checks and landing](usage/checks-and-landing.md) has every answer.

## Tell the sessions working on a file

To reach every session working on `src/session.rs` without naming one, run:

```sh
langspan message WORKSPACE "refresh now needs a deadline." src/session.rs --to-path --request-id m1
```

Each such session gets the message once, at its next briefing within 30
minutes. `langspan status` lists the messages still waiting.
[Message delivery](concepts/message-delivery.md) shows a full run.

## See what other sessions are doing

| To see | Run |
| --- | --- |
| Every workspace, session and open hold | `langspan status` |
| What a session would be told now | `langspan brief SESSION --request-id ID` |
| Read a status snapshot in a script | `langspan status --json` |

`brief` is a peek: it delivers no message.

## Find where a name is defined and what uses it

```sh
langspan graph references WORKSPACE refresh
```

```text
src/session.rs:1 function refresh (exported) — pub fn refresh(token: &str, deadline: Instant) -> Session
src/login.rs:4 mentions refresh
Matches are by name, not resolved uses. Index: 2 of 2 supported files at their current content.
```

Matches are by name, not
resolved types; [look up symbols](usage/look-up-symbols-and-affected-files.md)
has every query.

## Make a held edit wait instead of being refused

By default, an edit of a function another session is editing is refused at once;
an edit elsewhere in that file waits a moment first. To make every such edit wait up to 1.5 seconds for the holder, run:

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
