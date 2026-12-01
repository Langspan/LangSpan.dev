# Cost per accepted change: protocol (#935)

Use this protocol for the new matrix in #975. It extends the
[shared-checkout runs](../k1-shared-checkout/README.md) and the
[long-run protocol](../../../benchmarks/coordination/README.md#scoring-a-long-backlog-run).
Record the protocol commit with each trial. Date and explain any later
amendment here and keep every trial run under the earlier version.

## Arms

The harness's four arms form a two-by-two. Every arm gets the same gate,
tests, repair budget and duty to land its own work.

| | Without LangSpan | With LangSpan |
| --- | --- | --- |
| One warm Git worktree per session | `worktrees` | `langspan` |
| One shared checkout | `shared` | `langspan_shared` |

After the skill-trim and compact-notice variants exist (#974), the two
LangSpan arms also run with the trimmed skill, with the compact notice and
with both. The untrimmed form stays as the comparison.

### Common gate and budget

Prepare every checkout from the same fixture commit for the family and seed.
Use the same host, model, tool permissions, task prompts and session time
limit (1,200 seconds) for the four arms in a comparison. Give each session
the job of committing its own change and landing it on the trial's target
branch. Run the fixture's package tests on the combined candidate before
each landing. A failed gate leaves the target at its previous commit.
Record the target commit and run the independent
[family oracle](../../../benchmarks/coordination/oracle.py) on its tree.
Record each task's result and the combined verdict.

If the combined first pass fails, allow one repair session for the whole
trial. Give it the first-pass findings, the same tools and 1,200 seconds.
The repair session must land its correction through the same gate. Grade
the target again and retain both verdicts.

The [current harness](../../../benchmarks/coordination/README.md#what-each-arm-provides)
gives `worktrees` separate clones and integrates isolated branches on the
sessions' behalf for these families. Before collecting the matrix, check
that all four arms implement the layouts and landing duties above. Keep
the earlier shared-checkout trials as a separate experiment.

## Workloads

Chosen now: the interface-changing families `discovered_change` and
`private_decision`, at N = 2 and N = 5 sessions, seeds 1 to 5, in every arm.
That is 2 families × 2 counts × 5 seeds × 4 arms = 80 trials before the
variants. No workload is added or dropped after a trial has run.

## What each trial must record

One row per trial and per change, never only an aggregate:

- whether the change reached the target branch, and whether it passed the
  independent acceptance suite, at first pass and after the repair round;
- tokens, wall time and tool calls per session;
- cost lines charged to the arm that incurred them: installs, CI minutes,
  retries, abandoned work, human interventions (each prompt answered, each
  restart) and time waiting in the landing queue;
- failed, timed-out and abandoned changes, kept in the same table.

## Measures

1. Cost per change that reaches the target branch and passes the acceptance
   suite: the arm's total cost, including the lines above, divided by those
   changes.
2. Accepted changes per million tokens and per elapsed hour, counting the
   repair in both totals.
3. Paired times and outcomes: the same family, count and seed in each arm,
   compared pair by pair.

A failed change still contributes to its arm's total cost.
For an arm with zero accepted changes, publish the total cost and a zero
count. Leave the per-change quotient undefined. Report token, time and
other cost units separately. Identify missing measurements in each row.

## Reading the result

The winner is published whichever arm it is. With five seeds per cell the
report gives each pair's numbers and the sample size; it states no rate,
percentage of savings or general claim beyond those trials. A gain in cost
that comes with fewer accepted changes, or with more human interventions,
is reported as such. Nobody answers a permission prompt, and the agents run
on their own sign-in, not the owner's.
