# A lead that doesn't do the work

PAR-003 keeps the lead's hands off the tasks. Telling a lead to delegate
leaves the choice to the model: in DeepSeek's scheduling experiment (SRC-009,
five runs per design, which its authors call indicative only), "use a
subagent when appropriate" delegated in no run, and a stronger
delegation-first prompt in four of five. In the fifth run, the model judged
the work small and did it itself. DeepSeek's answer is structural: the
routing layer only talks to people and dispatches tasks, and it can run
without a shell. The [reported figures](../../../../docs/engineering/sources.md#reported-figures)
carry the caveats; none is a LangSpan result.

## The discipline

1. The lead has only dispatch and message tools.
2. It sends every task to a worker in the background and never waits for
   one. A lead without work tools can still block on a foreground worker
   (SRC-010, one run).
3. Workers report a short conclusion with the check they ran and where the
   evidence is; the detail goes on the pull request (PAR-009). The lead
   can't open files, so the evidence has to be in the report.
4. A lead's "all fixed" is not acceptance. Run the protected check on the
   combined tree.
5. Code, not a model, routes what it can: LangSpan decides admission in code,
   and a held file goes to its owner without the lead (PAR-014).
6. A worker that loops without progress is stalled (PAR-012). DeepSeek's
   article describes its separate watchdog session, which judges whether
   each worker makes real progress; the public prototype's docs don't
   mention one.

## In Claude Code

The repository's `.claude/agents/lead.md` and `.claude/agents/worker.md`
implement steps 1 to 4. Start the lead with `claude --agent lead`.

- `tools: Agent(worker), SendMessage` limits the lead to starting `worker`
  agents and messaging them. The `Agent(type)` allowlist applies only when
  the agent runs as the main session; as a subagent, the type list is
  ignored.
- `background: true` keeps a worker in the background even when the lead
  asks to wait for it.
- `disallowedTools: Agent` stops a worker from starting its own agents.
  Remove it only with a recorded ceiling (PAR-012).
- Neither file sets `permissionMode`: a worker's permission prompts reach
  the person, and no agent's message counts as their approval.
  `--allowedTools` approves tools; it doesn't remove any.
- Neither file sets `model`, so both use the session's model. DeepSeek
  reports that a lighter model often serves the routing layer; that is
  untested here.

These fields were checked against the
[Claude Code subagent documentation](https://code.claude.com/docs/en/sub-agents)
on 3 December 2026. The files have not yet been run in a measured LangSpan
swarm; benchmark case B07 grades whether a lead edits nothing and dispatches
in the background.
