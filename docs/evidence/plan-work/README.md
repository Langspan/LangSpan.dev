# Two real sessions work the groups `plan` gives: native-host evidence

**Recorded:** 29 November 2026, macOS 27.2 (arm64), Claude Code 2.1.332 run
headless (`claude -p`), a debug build of `trunk`, hooks installed with
`langspan hooks install claude-code --apply` in a temporary Git repository
with its own coordinator. Sign-in was the agents' own folder
(`CLAUDE_CONFIG_DIR`), `--permission-mode default`. Each session's allowed-tools
list named only the one `langspan` command it ran and `sleep 60`, so no prompt
was approved by any mechanism. Issue #34. Paths are rewritten to `/work/demo`.

Run: `LANGSPAN_LIVE_CLAUDE=1 LANGSPAN_LIVE_EVIDENCE_DIR=DIR cargo nextest run
--test claude_plan_work --run-ignored only`
([test](../../../tests/live/claude_plan_work.rs)). One run, which passed.

## What ran

1. The repository has `src/net.rs` (defines `upload`), `src/cli.rs` (calls it)
   and `src/ui.rs` (neither). A hook-driven session that does no work started
   the index, which scanned all three.
2. The test, standing in for the person, ran `langspan plan live --units
   units.json` for three units, `net`, `cli` and `ui`, one file each.
3. The person dispatched the first group to one real Claude Code session and
   the second to another. Each ran one `langspan admit` for its group's files
   (a 60 s lease), then `sleep 60` so the lease stayed live.
4. With both sessions running, the test ran `plan` again.

## Observed

- [session-output.txt](session-output.txt): the first plan grouped `net` and
  `cli` (edge `mentions`, name `upload`) and put `ui` alone, with the index
  coverage (3 of 3 files current) and nothing live. Both sessions ran their
  `admit` command with the Bash tool. The second plan listed `net` and `cli` as
  held by the first session and `ui` by the second.
- [langspan-events.json](langspan-events.json): two `lease_granted` events and
  no `write_refused` event.

## What this does and doesn't show

It shows that two real sessions took the two groups at the same time with
neither admission refused, and that `plan` named the live holders of each
group's files. The sessions admitted files; they didn't edit them, so no host
wrote code under the groups, and a person (the test) chose the dispatch. It
does not show that the split saved repair or relay over working without it,
that the groups are right for a task a model understands better than a name
match does, or any result on another host
([mission](../../mission.md#what-success-means)). The grouping rules, the
bounds, the missing-scan answer and the live overlap with an intent are covered
by `crates/langspan-core/tests/plan_work.rs` and `tests/graph.rs`.
