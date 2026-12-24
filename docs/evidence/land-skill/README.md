# The `langspan-land` task skill on a real host: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`. Sign-in was the agents' own
folder. Part of #87 (part 2, acceptance 7).

Run: `CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test
live --run-ignored only claude_land_skill::`
(the test went on 24 December 2026 with the queue it drove).

## Observed

The test makes a bare remote, a checkout with `main` and two branches that
touch different files, a real coordinator and a registered workspace. It
installs the skills with `langspan install --skill --hosts claude-code --apply`
into a temporary home and copies the three `SKILL.md` files byte for byte into
the checkout's `.claude/skills` (the agent's own folder is never written). The
agent got `--mcp-config` for `langspan mcp` and only `Skill` and three landing
tools in `--allowedTools` (`--permission-mode default`, no prompt answered, no
mode that skips prompts).

The prompt named the task and the check command, not the order. The agent's
tool calls, in order: `Skill` (`langspan-land`); `Bash` `langspan integrate
check ...` twice (declined by the host's permission prompt, never approved);
`langspan_integrate_check`; `langspan_land` with `apply: false`;
`langspan_land` with `apply: true`. The remote's `main` then held `A` in
`a.txt` and `B` in `b.txt`, and the agent reported exit 0 at every step.

So the agent loaded the skill, checked before landing, previewed, landed with
`apply`, and used no hand push.

## Not shown

- **The busy path.** No other landing held the push turn, so reading the queue
  after exit 7 was not exercised here.
- **A changed approach.** Without the skill no run was made, so this does not
  show that the skill caused the order.
- **Sample size.** One passing run and one earlier run in the record: the agent
  loaded the skill and called `langspan_integrate_check`, then stopped before
  landing (the check call was its last, with no `land`), and the test failed.
  One model, one host.
- **Other hosts.** Claude Code only; the skill reached the agent as a project
  skill, not from the user folder.
