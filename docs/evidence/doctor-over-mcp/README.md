# `langspan_doctor` on a real host: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`. Sign-in was the agents' own
folder. Part of #88 (acceptance 4).

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
claude_doctor --run-ignored only` ([test](../../../tests/live/claude_doctor.rs)).

## Observed

The test installs LangSpan's Claude Code hooks into a temporary home with
`langspan install --hosts claude-code --apply`, removes the `Stop` hook from
that home's settings, and starts a real coordinator. It runs `claude -p` with a
`--mcp-config` file for `langspan mcp`, the temporary home as `HOME` and
`CLAUDE_CONFIG_DIR` of the server, and only `mcp__langspan__langspan_doctor`
in `--allowedTools` (`--permission-mode default`, no prompt answered). The
agent called the tool, and the second of two passing runs quoted:

> The claude-code install is missing the **`Stop`** hook event. ... Doctor
> says this happens when the install was done with an earlier version. ...
> Run the dry run first ... `langspan install --hosts claude-code`, then add
> `--apply`.

The test then compared every file in the temporary home before and after: no
change.

A first run failed and is kept in the record: the server's `CLAUDE_CONFIG_DIR`
was still the agents' sign-in folder, so the tool diagnosed that folder
instead of the temporary install. The doctor read it and wrote nothing; the
test now sets the server's environment.

## Not shown

- **A changed approach.** The agent reported what the tool returned and named
  the command; whether that saves a person work is not measured.
- **Other hosts.** Claude Code only.
- **Sample size.** Two passing runs and one failed run, one model.
