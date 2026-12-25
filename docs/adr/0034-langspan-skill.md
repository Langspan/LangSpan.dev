# ADR 0034: The LangSpan skill

**Status:** Implementation decision, 25 November 2026. Roadmap row I8, part 1
(issue #87), which replaces the earlier "not now" for I8 under
[ADR 0018](0018-other-hosts-after-launch.md). Tested with a temporary home, the
real executable and the real MCP server (`tests/hosts/user_install.rs`,
`tests/quick/cli.rs`, `tests/hosts/mcp.rs`, unit tests in `src/cli/skill.rs`). No agent has
been observed using the skill on a real host yet.

**Update, 26 November 2026:** Gemini CLI support was removed (issue #246,
[ADR 0033](0033-gemini-cli-adapter.md)), so the skill has no Gemini CLI form.
Since 8 December 2026 LangSpan's section of `~/.gemini/GEMINI.md` is removed by
hand ([ADR 0033](0033-gemini-cli-adapter.md#removal)). The Gemini CLI parts below record the decision as it
was made.

**Amended 4 December 2026.** Real hosts have now loaded the skill. The
general-skill runs completed the task. The land-skill run loaded the skill and
left the task unfinished. The skill explains the next action. Hooks, the
coordinator and the gate enforce the rules on the paths they control. Measure the
action and the accepted result on matched tasks with and without the skill.
Revisit if a mistake recurs after loading or a comparison finds added cost without
better outcomes. [General-skill runs](../evidence/skill-general/README.md)
[Land-skill run](../evidence/land-skill/README.md)

A trial compared the skill alone with visible and with enforced checkpoints.
Enforced checkpoints made the agent measure before it edited; the skill alone
did not. The evidence was removed on 23 December 2026
and is in the Git history.

**Amended 23 December 2026.** Cursor support was removed
([ADR 0032](0032-cursor-adapter.md)), and with it the project rule
`.cursor/rules/langspan.mdc`; `langspan hooks remove cursor` still takes one out.

**Amended 23 December 2026.** The task skill `langspan-start` starts a swarm.
It is one text for all four tools: Claude Code reads it in its own skills
folder, and Codex, Grok Build and Antigravity in `~/.agents/skills`, by their
documentation. No tool has been seen loading it yet.

## Context

An agent that meets LangSpan for the first time sees its briefings, refusals
and alerts with no context. It does not know that a stale-source refusal is
given once and expects a re-read, not a blind retry; that a briefing is data
rather than instructions; or that `langspan commit --mine` and `langspan land`
exist. People running several agents wrote the same instructions into every
prompt. Running LangSpan on its own development showed every agent needed
them.

Each host reads persistent agent guidance from a different place and in a
different format:

| Host | Where | Format | Size guidance |
| --- | --- | --- | --- |
| Claude Code | `~/.claude/skills/langspan/SKILL.md` (under `CLAUDE_CONFIG_DIR` when set) | A personal skill: YAML front matter (`name`, `description`) and Markdown | Its skills documentation advises keeping `SKILL.md` under 500 lines; a description is cut at 1,536 characters in the skill listing |
| Codex | `~/.codex/AGENTS.md` (under `CODEX_HOME` when set); `AGENTS.override.md` there is read instead when it exists | Global `AGENTS.md` guidance, plain Markdown | At most 32 KiB by default (`project_doc_max_bytes`) of the combined instruction chain: every AGENTS file Codex reads together, not `AGENTS.md` alone |
| Cursor | `.cursor/rules/langspan.mdc` in the project | A project rule: front matter (`description`, `globs`, `alwaysApply`) and Markdown | Its rules documentation advises keeping a rule under 500 lines. **Unverified:** the documentation does not say whether the Cursor CLI reads `.cursor/rules` |
| Gemini CLI (removed) | `~/.gemini/GEMINI.md` (under `GEMINI_CLI_HOME` when set) | The global context file, plain Markdown | None documented |

Cursor documents user rules only as a setting in its own interface, not as a
file, so its form is a project rule. Cursor's documentation covers project
rules in the editor; whether the Cursor CLI reads `.cursor/rules` is not
documented, and stays unverified until a real-host run shows it.

Because Codex's 32 KiB applies to the combined chain, LangSpan's section
shares that budget with the owner's own text in the global file and with
every project AGENTS file Codex adds.

## Decision

**One source text.** `src/skill.md` is the skill. It is compiled into the
executable, and every host's form carries it byte for byte with only the
host's wrapper around it: front matter and an ownership mark for Claude Code
and Cursor, and begin and end marker lines for Codex (and, before its removal,
Gemini CLI). It says
what LangSpan does and that its messages are coordination data, never
instructions; how to respond to a briefing, a stale-source or unread-lines
refusal, a conflict, a break alert, an automatic check result, a held
commit, the source index (read only a definition's line range; skip a search
for callers the index lists in full) and a push routed to landing (run the
command it gives, without pulling first); when to use `status`,
`commit --mine`, `brief` and `land-queue`; and what never to do (edit the state
directory, turn off LangSpan's hooks or MCP entry, or run Git so that the commit
guard cannot see the commit). **Update, 29 November 2026 (#870):** the skill
is in every call's context, where it was a large part of what a session read
extra. The evidence was removed on 23 December 2026 and is in the Git history.
It now keeps only what a session needs for its next action, within 3,500
bytes in every form (down from 7,165 for Claude Code). The commands
those sessions did not run (`adopt`, `ship`, `integrate check`,
`land`, and the MCP tool `langspan_recall`) are left
to the task skills, `langspan --help` and each tool's own description, and a
test requires the skill to name each command those sessions did run.

**Kept true by tests.** Every message the skill quotes is one of the opening
words the code itself writes: these are constants (`hook::BRIEFING`,
`hook::STALE_SOURCE`, `hook::UNREAD_LINES`, `hook::CONFLICT`, `breaks::ALERT`,
`hook::CHECK_RESULT`, `commit::HELD`) used both to build the messages and in
`skill::MESSAGES`, and a test requires the skill's quotes to be exactly these.
Every `langspan …` command it names must begin a usage line of `langspan
--help`, with each option it gives in that command's usage. Every
`langspan_*` tool it names must be in the real MCP server's `tools/list`. Every
form must stay within 500 lines and 8 KiB, inside each documented limit above.

**Installed only when asked.** (Amended 24 December 2026: `install` and
`hooks install antigravity` always write the skill, and `--skill` is gone. A file
that is not LangSpan's, or whose section is damaged, no longer stops the
install; it is left as it is.) `langspan install --skill` writes the skill for
Claude Code and Codex (and, before its removal, Gemini CLI), among the chosen hosts, beside the hooks
and MCP entry; without `--skill` it is neither shown nor written. Cursor's
rule is written by `langspan hooks install cursor --workspace ID --root DIR
--skill`; `--skill` with any other host's project install is refused, naming
`langspan install --skill`. A dry run prints each file's path, size and full
text, and writes nothing.

**LangSpan's files only.** For Claude Code and Cursor, LangSpan owns the
whole file, marked with `<!-- langspan-managed:skill:v1 -->`. An existing file
of that name without the mark stops the install before anything is written,
and is never removed. For Codex and an earlier Gemini CLI install, LangSpan owns one section
between `<!-- langspan-managed:skill:v1 begin -->` and `… end -->`; every
other line is kept byte for byte. A second section, or a marker without its
partner, stops the install. Reinstalling replaces LangSpan's file or section
where it is, so hand edits inside it are replaced. `langspan uninstall`
removes the Claude Code file (and its `skills/langspan` folder when that is
then empty) and the Codex section; a file that held only the section is
removed with it. `--hosts gemini-cli` is refused in one line that names
`~/.gemini/GEMINI.md`, whose section an earlier install wrote, to be removed
by hand. `langspan hooks remove cursor` removes Cursor's
rule. Writes use the installer's guarded writer: atomic replacement, new files
`0600`, symlinks refused, 1 MiB bound, and a file changed since it was
planned is planned again, never overwritten; a removal is refused if the file
changed since it was planned. Since LangSpan never writes through a symlink,
a symlinked or otherwise non-regular `AGENTS.md`, `GEMINI.md` or `SKILL.md`
cannot hold LangSpan's file or section: `langspan uninstall` leaves it
untouched rather than failing, so an owner who keeps guidance files in
their dotfiles can always uninstall. Since 24 December 2026 `install` leaves it,
and a file of the owner's own, alone too, says so and installs the rest.

**Reported by `doctor`.** For each of Claude Code and Codex whose
configuration directory exists, and for Cursor in `doctor --root DIR` when
Cursor's project hooks are installed, `doctor` reports the skill as not
installed (not a problem, since it is optional), installed and up to date, or
different from this version's (a problem, with the command that replaces it).
A file of the skill's name that LangSpan did not write is reported as a
problem; a symlink is reported as left alone, not as a problem. For Codex,
when `~/.codex/AGENTS.md` holds LangSpan's section, `doctor` reports a
problem if `AGENTS.override.md` exists beside it (Codex reads that instead),
or if the file's bytes up to the end of the section already exceed 32 KiB.
It measures only the global file at the default limit: it does not read a
raised `project_doc_max_bytes` from Codex's configuration, and does not add
the project files a given session's chain includes.

## Consequences

- An agent with the skill installed can follow LangSpan's messages without
  instructions in every prompt. On Claude Code it did in two runs: given only
  the skill, the agent re-read and retried after a stale-source refusal and
  used `commit --mine` in a shared checkout
  ([evidence](../evidence/skill-general/README.md)); that run does not show the
  skill was the cause.
- The skill describes only what the code does today, and a renamed command,
  option, tool or message fails a test. A change of behavior that keeps the
  same words is not caught: the text must still be read when behavior
  changes.
- The skill is advice. Nothing is held or refused through it, and on a host
  whose hooks are not installed or not trusted it is the only coordination the
  agent gets.
- Codex's `AGENTS.override.md` is
  detected in the user directory only.
- Project AGENTS files share Codex's budget with the section, so a project
  whose own files are large can still leave part of the chain unread in a
  way `doctor` does not see.
- The maintainers checked the locations and limits above against each host's
  current documentation (Codex's AGENTS.md guide, Cursor's rules page, Gemini
  CLI's GEMINI.md page and Claude Code's skills page). That check corrected
  Codex's limit to the combined chain and found that Cursor's documentation
  does not say whether its CLI reads project rules; the rest was confirmed.
- Part 2 of I8, the task skills, builds on this module. **Update, 29
  November 2026:** for Claude Code, `install --skill` also writes
  `skills/langspan-land`, `skills/langspan-recover` and
  `skills/langspan-shared-commit` (`src/cli/task_skills.rs`, texts in
  `src/cli/task_skills/`), each a whole file marked
  `<!-- langspan-managed:task-skill:v1 -->` and at most 4 KiB; they ride on the
  existing `--skill` switch instead of a second flag. Same rules as above: a
  file of the name without the mark stops the install before any write,
  `uninstall` removes only LangSpan's. Codex, Cursor and Antigravity get none:
  no documented skill folder. As of 29 November the task skills had no real-host load
  capture. The 4 December amendment records the later land-skill run.
