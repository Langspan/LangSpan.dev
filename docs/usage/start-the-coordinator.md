# Start the coordinator

**For:** developers who run LangSpan on their own machine, from a release or a
source build.
**Covers:** how the coordinator starts, how to run it in the foreground, which
state directory it uses, and when it stops.
**Before you start:** install LangSpan ([install a release](install-a-release.md)
or [build from source](build-from-source.md)).

## How it starts

`langspan setup` installs the coordinator as a login service. Without it, a
hook or `langspan mcp` that finds no coordinator for its state directory
starts `langspan daemon` in the background, so even a source build needs no
terminal kept open.

```mermaid
flowchart LR
    Hook["Hook or langspan mcp"] -->|"asks"| Found{"Coordinator for<br/>this state directory?"}
    Found -->|"yes"| Use["Uses it"]
    Found -->|"no, login service names it"| Svc["Login service starts it"]
    Found -->|"no, no service"| Auto["langspan daemon<br/>started in the background"]
    Auto -->|"logs the start"| Log["hook stderr and daemon.log"]
```

*Figure 1. A hook or `langspan mcp` uses the coordinator it finds. It starts
one itself only when neither a coordinator nor a login service exists for its
state directory.*

The automatic start follows these rules:

| Rule | Detail |
| --- | --- |
| When | Only when no login service of LangSpan's names that state directory. |
| How many | Never a second coordinator for the same state directory. |
| Time | At most half of the hook's remaining budget. |
| Log | The start goes to the hook's stderr and to `daemon.log` in the state directory. |
| Turn it off | Set `LANGSPAN_AUTOSTART=off`. |

While the coordinator waits for a Git read, other sessions can still get
admission and renew landing turns. If a request returns
`coordination_unavailable`, retry with the same request ID and arguments.

If requests keep timing out, run `langspan doctor`. When the state owner's
queue fills or misses its status deadline, doctor names it. Run doctor again
to see whether the queue has drained. Restarting ends active leases.

### The environment it keeps

A coordinator started this way keeps only the environment it needs, not a
host's API keys:

- `HOME`, `PATH`, the locale and `XDG_*`;
- the host configuration directories `CLAUDE_CONFIG_DIR` and `CODEX_HOME`;
- the SSH agent socket and the desktop session variables.

A relative host configuration directory is made absolute against the caller's
working directory, since the coordinator runs in `/`.

The login service sets `PATH` to the one setup ran with, so automatic checks
find the same tools. It keeps `CLAUDE_CONFIG_DIR` and `CODEX_HOME` if they
were set then, so its host checks read the directories
setup installed into. [ADR 0040](../adr/0040-one-command-setup.md) records the
details.

## Run it in the foreground

From the LangSpan repository root:

```sh
./target/release/langspan daemon
```

## Choose the state directory

The default state directory is `$XDG_STATE_HOME/langspan` or
`$HOME/.local/state/langspan`.

| To | Use |
| --- | --- |
| Choose another directory | `--state-dir DIR` or `LANGSPAN_STATE_DIR` |
| Coordinate local edits | The same directory for every hook, CLI and MCP client |

Setup leaves the directory out of the user-level entries of Claude Code,
Codex and Cursor when it is the default under `$HOME` and `XDG_STATE_HOME`
is unset or empty. A host started with `XDG_STATE_HOME` set then uses
another directory than the coordinator. `langspan doctor` run from that
environment reports it and gives the setup command that pins every entry to
the coordinator's directory, so the coordinator stays where it is.

Each machine runs its own daemon; remote sharing is a separate setup
([share context through a Git remote](share-context-through-a-git-remote.md)).
The daemon requires owner-only permissions and does not change workspace
files.

## When it stops

The daemon checks its state directory every second. It exits if the directory
was removed, was replaced by another folder at the same path, or is no longer
owner-only. It logs a `daemon_stopping` line with the reason.

| Reason | Cause |
| --- | --- |
| `state_directory_removed` | The state directory was removed. |
| `state_directory_replaced` | Another folder now sits at the same path. |
| `state_directory_not_private` | The directory is no longer owner-only. |
| `signal` | SIGTERM, SIGINT or SIGHUP; exit status 0. |
| `idle` | A debug build only; see below. |

The next hook or `langspan mcp` call starts a coordinator for the folder now at
that path, as it would after any stop. A folder that others can open is
refused at start.

### Signals

SIGTERM, SIGINT and SIGHUP stop the daemon between requests, with reason
`signal` and exit status 0. `langspan uninstall --apply` sends SIGTERM.

A daemon that stops while an automatic check runs cancels the check and kills
its command's process group first, waiting up to two seconds for it. A check
still running then is logged as `auto_check_not_stopped`. SIGKILL can't be
caught, so a running check outlives a daemon killed that way.

### Idle exit in a debug build

A debug build of the daemon also exits after five minutes with no client and
no automatic check running (reason `idle`), so a coordinator left by a test
that was killed ends by itself. The test-only variable
`LANGSPAN_TEST_IDLE_EXIT_MS` changes that limit (`0` turns it off). A release
build has no idle exit and ignores the variable.

## Check that it worked

Run `langspan doctor`. It reports the coordinator's version and process, as in
the example under
[mixed versions after an upgrade](retries-and-recovery.md#mixed-versions-after-an-upgrade).

## Next steps

- [Set up in one command](set-up-in-one-command.md)
- [Configuration and limits](configuration-and-limits.md)
- [Retries and recovery](retries-and-recovery.md)
