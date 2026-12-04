---
name: multi-agent-scaling
description: Decide how many agents to run on a goal, split the work and coordinate them economically. Use when asked to parallelize work, run a swarm or crew, clear a backlog with several agents, lead a request with worker agents, set up a lead that hands work to workers, maximize agent throughput, make parallel execution more efficient, or decide whether more agents would help.
---

# Multi-agent scaling

More agents help only while there is ready, independent, checkable work.
Clear the shared blocker first, keep the shared state in the coordinator,
and stop when the next agent costs more than it saves.

## Load

From the [catalog](../../../docs/engineering/catalog.md): PAR-001 to PAR-016,
ORG-014 Verification-weighted budget, ORG-015 Foundation before automation,
SYS-001 Liveness, SYS-002 Deadlock freedom, VER-002, VER-007, VER-011 and
REV-009. Load `invariants-and-concurrency` for contention and waits,
`test-integrity` for the checker and `product-value-research` to measure the
result.

## Protect first

- Set the budget before starting: workers, time, tokens and cost. Don't spend
  beyond it or start agents without authorization.
- Budget the machine too. Share one checkout and one build cache. Create a
  separate worktree or build folder only when the task needs isolation.
  If you create one, remove it once its work has landed and the tree is clean.
- Allow at most about one heavy build per three CPU cores at a time. Stop
  adding agents when load exceeds the core count or the coordinator slows.
- Each task has an independent check; the combined tree gets the landing
  gate.
- Use LangSpan's coordination records, leases and landing rather than a
  second task list or lock file.

## Method

1. **Define the outcome and the checker:** what accepted means for each task
   and for the whole.
2. **Pilot** a representative task with the intended model before scaling.
3. **Build the dependency graph** from the actual failures and code owners.
   Group symptoms by root cause.
4. **Clear the critical path.** One agent fixes a shared blocker; then rerun
   and regroup what is left.
5. **Size the crew** to the count of ready, independent, checkable tasks.
   Use one worker for one serial blocker. When several independent tasks are
   ready, compare a small crew with the single-worker baseline. Three to five
   is a reported host suggestion. Check present capacity and the authorized
   budget before adding a worker.
6. **Assign one lead** and bounded scopes with acceptance criteria. Record
   a worker ceiling, time/cost limit, parent owner and stop condition before
   permitting any further delegation. The lead doesn't do tasks: it sends
   each one to a worker in the background, never waits for one, and talks
   to the person only for a decision or a sign-off. Remove its work tools
   rather than asking it to delegate; see [lead and workers](references/lead-and-workers.md).
7. **Keep claims short and recoverable,** and give every wait a bound.
   Accept a result only from the current claim: a worker whose claim lapsed
   can't complete a task another has taken (PAR-005).
8. **Partition a monolithic failure** against a trusted reference to find
   which part breaks.
9. **Verify each task and the combined tree.** A worker's report is a short
   conclusion with the check it ran and where the evidence is. Neither that
   report nor the lead's summary of it is acceptance. Then measure accepted work per
   hour and per unit of cost, with waits, duplicate work and rework.
10. **Shrink or stop** when progress stalls or the marginal gain falls, and
    always end with a report.

## Tools

- `langspan dispatch run --max N` and `langspan dispatch status` for agents
  started from the issue queue.
- `langspan status` and Live for who holds what and who waits.
- `langspan message` and `langspan handoff` for the lead and workers.
- In Claude Code, `claude --agent lead` starts a lead limited to starting
  `worker` agents and sending messages (`.claude/agents/`).
- `python3 -I -B scripts/experiment-ledger.py` to compare crew sizes.

## Examples

- Good: 200 red tests after an upgrade. One agent fixes the shared breaking
  change, 150 go green, the remaining 50 fall into 4 causes, and 4 agents fix
  them.
- Compare the [worked critical path and marginal cost example](references/worker-economics.md) before expanding a crew.
- Compare the [prompt-cache rules](../performance-engineering/references/prompt-cache.md) before switching a running session's model, compacting a lead or connecting an MCP server mid-run (PAR-015).
- Bad: 200 agents, one per failing test, all fixing the same first failure.
- Bad: on 4 December 2026, the lead gave each worker a worktree and a build
  folder. The machine had 206 worktrees and 15 build folders. Three
  coordinator jams stopped all landings. [Issue #1249](https://github.com/Langspan/LangSpan.dev/issues/1249)
- Good: a lead, workers with a clean context and an agent whose job is to
  disagree found 66 of 70 planted bugs in each of three runs, against 14 to
  27 for one agent. The arms differ in structure and in compute.
- Bad: 700 agents reviewing each other's findings with no end condition and
  no final report.
- Bad: a lead told to use a subagent "when appropriate" that does every task
  itself while new messages keep interrupting it.
- Bad: a lead that reports all five bugs fixed when none of the maintainers'
  test groups passes.

## Evidence and acceptance

- The dependency graph, assignments and budget history.
- Each task's check result and the combined tree's gate result.
- Accepted throughput and cost compared with fewer agents.
- The final report: done, open, cost, time, agent count and why it stopped.
- For each run, the stop reason (finished, time limit, budget, refusal) and
  its last saved result, checked on its own. Some hosts show a refusal as a
  timeout or an empty answer.

## Continue, stop or escalate

- Stop when the budget is reached, progress stalls or the checker can't keep
  up.
- Escalate a budget increase or a subjective, tightly coupled decision to the
  owner.

## Failure modes

- Sizing by backlog length.
- Giving each agent its own build folder.
- A flat swarm negotiating one lock.
- An agent's own report taken as done.
- A lead that does the work, or waits on a worker, while people wait on it.
- A session that loops without progress and looks busy.
- Claiming speed-up from the agent count.

Before closing the run, apply [compounding](../compounding/SKILL.md) to the lessons in the crew's evidence.
