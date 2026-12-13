# LangSpan with the Hermes agent

**For:** developers who run the Hermes agent and want its sessions
coordinated with other agents in the same repository.
**Covers:** installing LangSpan for Hermes, what a Hermes session gets, how to
check it, how to remove it, and its limits.
**Before you start:** install the `langspan` binary
([install guide](../install.md)) and run the Hermes agent once, so that its
profile `~/.hermes` exists.

Status: built from the host's documentation and source, and checked against a
real run of Hermes v0.23.5 ([ADR 0053](../adr/0053-hermes-agent-adapter.md)).

## Install

Hermes reads hooks only from its profile, so LangSpan installs them at the
user level, and only when you name the host.

1. Preview the change:

   ```sh
   langspan install --hosts hermes
   ```

2. Write it:

   ```sh
   langspan install --hosts hermes --apply
   ```

3. In a foreground `hermes chat`, approve each of LangSpan's four hook
   commands when Hermes asks. A gateway, cron or ACP session skips a hook you
   haven't approved.

Install appends one block to `~/.hermes/config.yaml` (or
`$HERMES_HOME/config.yaml`), between `# langspan:begin` and `# langspan:end`.
If your profile already has its own top-level `hooks:` key, install refuses
and prints the entries to add by hand; LangSpan doesn't merge your YAML.

## What the agent sees

Hermes runs `langspan hook hermes` at these events, each with a 5-second
timeout:

| Event | Tools | What LangSpan does |
| --- | --- | --- |
| `pre_llm_call` | | Once per turn: at the first, registers the session and adds the start briefing; then the prompt summary and news from peers. |
| `pre_tool_call` | `write_file`, `patch`, `terminal` | Answers `block` with a labeled reason for a conflict or stale source, which the model gets as the tool's error. |
| `post_tool_call` | the same, and `read_file`, `search_files` | Records the version read or written and a shell command's changes. |
| `on_session_finalize` | | Ends the session. |

## Check that it works

Run `langspan doctor` and look for the line for Hermes. From a run of a
development build of 0.16.2, with the home directory shown as `~`:

```text
ok hermes: LangSpan's hooks are in ~/.hermes/config.yaml. A Hermes session is placed in the directory its profile's state.db records for it, since the hooks report the gateway's directory, not the session's; a session with no row there gets no decision (ADR 0053, issue #719). The Hermes agent asks before it first runs each hook command; `hermes hooks list` shows which it approved.
```

Then run `hermes hooks list` to see which hook commands you approved.

## Remove it

To see what would change, then remove the block:

```sh
langspan uninstall --hosts hermes
langspan uninstall --hosts hermes --apply
```

The rest of `config.yaml` stays byte for byte.

## Limits

- Hermes runs hooks in its gateway process, so LangSpan reads each session's
  directory from the profile's `state.db`, read-only. A session with no row
  there gets no decision, and the host's own permissions apply.
- Tools other than `write_file`, `patch` and `terminal` that can change files,
  such as `execute_code`, aren't admitted.
- A V4A patch with `*** Move File:` isn't admitted.
- `langspan hooks install hermes` is refused: Hermes has no project hooks.

## Next

- [Quickstart](../quickstart.md): try two agents in one checkout.
- [The Hermes agent in the connect guide](../usage/connect-a-native-agent.md#the-hermes-agent)
