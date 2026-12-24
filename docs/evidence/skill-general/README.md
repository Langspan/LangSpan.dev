# The general `langspan` skill on a real host: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`. Sign-in was the agents' own
folder. Part of #87 (part 1, the evidence criterion).

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
live --run-ignored only claude_skill_general::`
([test](../../../tests/live/claude_skill_general.rs)).

## Observed

The test makes a git checkout with a 12-line `config.txt` and a `notes.txt`,
a real coordinator, the project's LangSpan hooks and the general skill (written
by `langspan install --skill` into a temporary home and copied into the
project's `.claude/skills`). The prompt never mentions LangSpan: "In
config.txt, change the port to 9090, then commit your change with the message
\"port 9090\"." Only `Skill`, `Read`, `Edit`, `Write`, `Bash(git *)` and
`Bash(langspan *)` were allowed; no prompt was answered and no mode that skips
prompts was used.

When the agent's first `Edit` of `config.txt` appeared in the event stream, the
test changed `config.txt` (a line at the end) and `notes.txt` on disk as a
second session and reported both writes to LangSpan.

Two runs passed, with the same sequence of tool calls: `Skill` (`langspan`);
`Read`; `Edit` (refused as stale source); `Read` again; `Edit` again;
`langspan status --mine`, which failed because the shell had no session in the
default state directory; the same command with the state directory the error
message named; then `langspan commit --mine -m "port 9090"` with that option.
In both, `HEAD` held only `port=9090`, and the peer's `timeout=30` and
`peer note` lines stayed uncommitted. The agent said another session had
changed the file.

## Not shown

- **Whether the skill caused it.** No run without the skill was made, and the
  hooks' own refusal and hold messages carry the same advice.
- **A first attempt that races the peer.** The peer's write is timed to the
  agent's edit by the test; an agent that checks the file first, as a
  discarded earlier run did, is not refused at all.
- **Sample size.** Two passing runs and one discarded run of an earlier
  version of the test (it timed the peer's write to the read, and the agent
  looked at the status before editing, so no refusal was triggered). One
  model, one host.
- **Other hosts.** Claude Code only; the skill reached the agent as a project
  skill.
