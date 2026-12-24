# The activity resource on Claude Code: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332, a
debug build of LangSpan, the agent's own sign-in folder (`CLAUDE_CONFIG_DIR`),
a temporary Git repository.

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
live --run-ignored only claude_activity::`
([test](../../../tests/live/claude_activity.rs)).

## Observed

A peer session `peer-a` declared work on `src/zebra_refresh.rs` through the
CLI. The LangSpan MCP server was added to Claude Code's local scope with
`claude mcp add`, so no approval prompt appeared. A session started in a
terminal, typed a prompt that began with the mention
`@activitylive:langspan://activity/live`, and asked the agent to quote the
file path in the attached activity that contains "zebra". The path appears
nowhere in the prompt.

Claude Code read the resource (its transcript showed the `resources` result,
collapsed), and the agent quoted `src/zebra_refresh.rs`. The test passed on 3
of 3 consecutive runs (41 s, 49 s, 46 s). The only prompt answered was the
folder-trust one.

An earlier manual run, before the state directory had owner-only permissions,
showed the failure path: the agent reported that the resource did not load and
why, and quoted nothing.

## Not shown

- **A changed approach.** The agent quoted the resource; this shows the
  resource reaching context, not a different choice.
- **Subscriptions on a host.** Claude Code was not observed acting on a
  `resources/updated` notice; the rate bound is covered by `tests/hosts/mcp.rs`.
- **Other hosts.**
