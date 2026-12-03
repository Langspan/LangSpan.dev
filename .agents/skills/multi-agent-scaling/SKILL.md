---
name: multi-agent-scaling
description: Decide how many agents to run on a goal, split the work and coordinate them economically. Use when asked to parallelize work, run a swarm or crew, clear a backlog with several agents, maximize agent throughput, make parallel execution more efficient, or decide whether more agents would help.
---

# Multi-agent scaling

More agents help only while there is ready, independent, checkable work.
Clear the shared blocker first, keep the shared state in the coordinator,
and stop when the next agent costs more than it saves.

## Load

From the [catalog](../../../docs/engineering/catalog.md): PAR-001 to PAR-013,
SYS-001 Liveness, SYS-002 Deadlock freedom, VER-002, VER-007, VER-011 and
REV-009. Load `invariants-and-concurrency` for contention and waits,
`test-integrity` for the checker and `product-value-research` to measure the
result.

## Protect first

- Set the budget before starting: workers, time, tokens and cost. Don't spend
  beyond it or start agents without authorization.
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
   permitting any further delegation.
7. **Keep claims short and recoverable,** and give every wait a bound.
8. **Partition a monolithic failure** against a trusted reference to find
   which part breaks.
9. **Verify each task and the combined tree,** then measure accepted work per
   hour and per unit of cost, with waits, duplicate work and rework.
10. **Shrink or stop** when progress stalls or the marginal gain falls, and
    always end with a report.

## Tools

- `langspan dispatch run --max N` and `langspan dispatch status` for agents
  started from the issue queue.
- `langspan status` and Live for who holds what and who waits.
- `langspan message` and `langspan handoff` for the lead and workers.
- `python3 -I -B scripts/experiment-ledger.py` to compare crew sizes.

## Examples

- Good: 200 red tests after an upgrade. One agent fixes the shared breaking
  change, 150 go green, the remaining 50 fall into 4 causes, and 4 agents fix
  them.
- For example, suppose one worker lands four checked changes in an hour and
  four workers land those same four in half an hour at twice the total
  compute. Elapsed speedup is 2×, worker efficiency is 2/4, and compute per
  accepted change doubles. Check queue and review time before buying another
  worker. Count failed attempts in total elapsed time and spend.
- For a subjective checkout redesign, keep one decision owner. Two bounded
  prototypes can still answer a named design question.
- Bad: 200 agents, one per failing test, all fixing the same first failure.
- Bad: 700 agents reviewing each other's findings with no end condition and
  no final report.

## Evidence and acceptance

- The dependency graph, assignments and budget history.
- Each task's check result and the combined tree's gate result.
- Accepted throughput and cost compared with fewer agents.
- The final report: done, open, cost, time, agent count and why it stopped.

## Continue, stop or escalate

- Stop when the budget is reached, progress stalls or the checker can't keep
  up.
- Escalate a budget increase or a subjective, tightly coupled decision to the
  owner.

## Failure modes

- Sizing by backlog length.
- A flat swarm negotiating one lock.
- An agent's own report taken as done.
- Claiming speed-up from the agent count.
