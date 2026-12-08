# A lead that doesn't do the work

PAR-003 keeps the lead's hands off the tasks. Telling a lead to delegate
leaves the choice to the model. The [reported figures](../../../../docs/engineering/sources.md#reported-figures)
carry the caveats; none is a LangSpan result.

## The discipline

1. Code, not a model, routes what it can: LangSpan decides admission in code,
   and a held file goes to its owner without the lead (PAR-014).
2. A worker that loops without progress is stalled (PAR-012).

## In Claude Code

- `background: true` keeps a worker in the background even when the lead
  asks to wait for it.
- `disallowedTools: Agent` stops a worker from starting its own agents.
  Remove it only with a recorded ceiling (PAR-012).
- Neither file sets `permissionMode`: a worker's permission prompts reach
  the person, and no agent's message counts as their approval.
  `--allowedTools` approves tools; it doesn't remove any.

Benchmark case B07 grades whether a lead edits nothing and dispatches in the
background.
