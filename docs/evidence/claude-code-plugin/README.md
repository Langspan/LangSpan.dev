# The Claude Code plugin: native-host evidence

**Recorded:** 28 November 2026, macOS 27.2 arm64, Claude Code 2.1.332
(`claude -p`, model `sonnet`), `langspan` 0.15.0 on `PATH`. One throwaway Git
repository and an owner-only state directory named by `LANGSPAN_STATE_DIR`.
Issue #85.

## Validation

`claude plugin validate packaging/claude-code-plugin` passed and listed the
ten hook events, the between-step watcher and the `langspan` stdio server. Its
one warning is the missing listing icon. `claude plugin validate .` passed for
the marketplace file.

## A session with the plugin

```sh
claude -p --plugin-dir packaging/claude-code-plugin \
  --permission-mode acceptEdits --output-format stream-json --verbose \
  "Use the Write tool to create plan.txt containing the single line: step one. Then reply with one word: done."
```

| What | Observed |
| --- | --- |
| Plugin loaded | The `init` message listed plugin `langspan`, version 0.15.0, source `langspan@inline` |
| MCP server | `plugin:langspan:langspan`, status `connected`, source `plugin` |
| Hooks | The hooks started the coordinator for that state directory. `langspan status --all` there showed the workspace registered at the repository root by the user-level form, and a lease for `plan.txt`, tool `Write`, session `claude-code.…`, status `completed`: admitted before the write and completed by the post-tool hook |
| Result | `done`; `plan.txt` written |

A first run with a state directory of mode 0755 wrote its file, and
`status` refused the directory as not owner-only, as it does for any command.
That run is kept here as a failure of the setup, not of the plugin.

The owner's Claude Code also had a user-level `langspan` MCP server, which
`init` listed beside the plugin's: the double registration the install guide
says to avoid.

## Not shown

- An install from the marketplace (`/plugin marketplace add`,
  `/plugin install`): it changes the owner's Claude Code configuration, so it
  was not run here.
- Two sessions seeing each other through the plugin, or a briefing's effect on
  an agent's next action.
