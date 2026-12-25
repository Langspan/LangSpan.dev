# ADR 0060: Queue ready landings and batch current waiters

**Amended 24 December 2026.** `langspan land COMMIT...` is the only landing.
The push turn and the batches described here were removed;
waiting commits are checked together by the line itself. See
[checks and landing](../usage/checks-and-landing.md#land-your-own-commits-under-the-repositorys-gate).

**Status:** Superseded for delivery by: [ADR 0065](0065-delivery-pipeline.md#earlier-clauses-superseded-in-this-repository),
4 December 2026, in part: packing landings into each turn of a fat gate, the
remote-tip handoff to a land session and the long waits. One push turn,
bounded batching, bisection and prompt promotion stand.
Accepted process decision for this repository, 1 December 2026.
Builds on [ADR 0007](0007-check-evidence-integration-and-landing.md) (exact
tree, push turn) and [ADR 0054](0054-landing-gate-declared-in-the-repository.md)
(repository gate and promote batch). It does not change the product rule that
LangSpan does not assign or sequence agent work
([ADR 0047](0047-coordinating-planned-work.md)).

**Status, 4 December 2026.** The amendment to the decision below gives a ready
landing the next free turn. Tier 1 has a single 59-second budget under the
turn ([ADR 0054](0054-landing-gate-declared-in-the-repository.md)). Every
trunk push starts the full Linux lane. A failed postsubmit holds the line
for an owner-directed revert. [Measurements and scope](0061-land-gate-matches-ci-full-lane.md#presubmit-and-postsubmit)

**Amended 23 December 2026.** Promotion was removed, so the promote batch and
"promote when green" no longer apply ([ADR 0054](0054-landing-gate-declared-in-the-repository.md#promotion-removed-23-december-2026)).
Landings in batches stand.

ADR 0047 records the limits of issue dispatch and
swarm task assignment.

## Context

This repository's landing gate (`scripts/land-gate.sh`, declared in
`.langspan/land.json`) runs a check close to CI's full lane. One run often
takes most of an hour. With many agent sessions finishing land-ready tips,
serial single-commit lands leave finished value sitting while the push turn
idles or serves one tip per gate.

Two different "batch" ideas collide in the docs:

- **Promote batch size** (value-first delivery, issue #740): keep promotions
  small; promote as soon as the integration branch is green; warn above
  `max_batch` (default 20) so a release does not grow without a signal.
- **Gate amortization**: fill each push turn with every landing that is
  already waiting, so one expensive gate covers many ready tips.

The product already amortizes the gate when landings wait together: the holder
of the turn gates recorded waiters in one run, oldest first, and bisects a
failing batch
(landings in batches).
What it does not do is invent work that nobody queued, push a tip that exists
only in a private worktree, or merge a GitHub pull request onto the default
branch in place of `langspan land`.

## Decision

**Keep the exact-tree gate and one push turn. Maximize landings per turn by
feeding the product's waiter batch, not by skipping the gate.**

**Amended 4 December 2026.** Queue a ready landing as soon as the lander can fetch
its commits. Start Tier 1 as soon as the turn is free, even for a single commit.
Batch only landings already waiting, within the existing limits, and bisect a
failed batch. A producer can hand the SHA and remote to a land session without
delaying the queue entry.

Release the turn after the push. Run the full Tier 2 suite outside the turn.
Promote the first eligible tree with a passing full record and the required GitHub
checks. Measure time from ready to queued separately from time in the turn.
Revisit if ready work waits for a batch to fill, the turn sits idle with waiters
or larger batches increase repair time.
[ADR 0054](0054-landing-gate-declared-in-the-repository.md)
[ADR 0061](0061-land-gate-matches-ci-full-lane.md)

### What the product forces (do not weaken)

| Constraint | Why it stays |
| --- | --- |
| One push turn per workspace and target | Two landings that test one tip and push another break the proof. |
| Gate on exactly the tree that will be pushed | PR CI on a feature tip is a different tree; it is an early signal, not the land proof. |
| Waiting landings batch under the holder | Amortizes a fat gate without a second turn. |
| Stop the line while the integration branch is red | A broken tip must not collect more landings. |
| No forced push; no GitHub merge of feature tips onto the integration or default branch while `land` owns that path | The gate is the only admission to the integration branch. |

### Operating standard of 1 December 2026

Read the packing and promotion instructions below with the 4 December
amendment. Queue immediately and promote only with the required evidence.

1. **Push the tip to the remote the lander can fetch** (`origin` for this
   repository) as soon as the tip is land-ready. A tip that exists only in a
   local worktree cannot enter a land batch.
2. **Queue `langspan land` as soon as the tip is reachable.** Prefer joining
   the push-turn line while another gate runs, so the product's waiter batch
   fills the next turn. Use a long enough `--wait-s` for a fat gate (up to
   3600 s).
3. **Leave no idle turn when ready tips exist.** When a land finishes, the
   next packed waiters start immediately. Prep (rebase onto the newest tip,
   push, overlap check) runs during the current gate, not after it.
4. **Producers finish stories; a land session absorbs them.** Producing
   sessions announce SHA, branch, remote and file overlap. The land session
   queues lands and watches the queue. It does not wait for a human to notice
   a finished pile.
5. **Prefer the product's multi-landing batch.** When one session holds many
   tips, naming several commits in one `langspan land` is fine if they combine
   cleanly; it is an orch convenience, not a second proof path. Conflict or
   gate failure still refuses or bisects as today.
6. **Watch PR CI in parallel.** Fix CI failures on tips that will land next.
   Green PR CI never replaces the land gate; red PR CI is a reason to fix
   before spending a turn.
7. **Promote when green, without waiting to grow a promote batch.** Gate
   packing and promote cadence stay separate: pack lands under the fat gate;
   promote as soon as the integration branch is green
   ([ADR 0054](0054-landing-gate-declared-in-the-repository.md) small batches).

### Roles in this repository

| Role | Owns |
| --- | --- |
| Producing session (for example Antigravity or Codex on a story) | Land-ready tip on `origin`, SHA, overlap list, PR CI green when a PR exists. |
| Land / orch session | Push-turn queue, next batch prep during a gate, land-gate log, promote when green, messages that name priorities. |
| Person running the agents | Owner grants, when to stop the line by hand, GitHub merge of the promote pull request when that is the chosen path. |

## Consequences

- Finished tips stop waiting for a free human or a free hour of gate time
  between single lands. Throughput rises with the fill factor of each turn,
  up to the product's waiter-batch limits (8 landings per batch, at most 4
  batches for the holder).
- Docs that said "land each change alone" meant "do not delay a ready change
  waiting for more to *start*". They now say that explicitly, and point here
  for gate amortization.
- A tip left only in a worktree is a process failure, not a product bug.
- Product gaps stay out of scope for this ADR: automatic discovery of
  unpushed tips, and a scheduler that starts land for every ready issue, still
  belong to planned-work coordination ([issue #384](https://github.com/Langspan/LangSpan.dev/issues/384)),
  not to weakening the gate.
