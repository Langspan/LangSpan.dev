# ADR 0017: Large coordination features wait for measurement

**Status:** Not now. Decided 25 November 2026.

## Context

Coordination tools can offer features that change how agents plan and record
work, not only what they are told. The capability review of 25 November 2026
([roadmap](../roadmap.md)) lists them as Missing or Partial.
Each is a sizeable piece of work, and each adds new state that every host
adapter, briefing and recap has to carry. None has been shown, in a
measurement, to reduce rework for agents that already get
briefings, stale-source refusals and region admission.

## Decision

These rows are not built for the launch. They are reconsidered only when a
retained run (a real-host demonstration or the benchmark re-run) shows
agents hitting the problem the feature solves, and the measurement says how
often.

| Row | Capability | LangSpan today | Revisit when |
| --- | --- | --- | --- |
| B11 | Standing decisions that hold a write which would reverse them | Notes (`remember`) inform; they never hold a write | A run shows an agent undoing a recorded decision. Taken up at the owner's request before a run showed it; issue #30 builds it in slices. The rules are in the core (`decisions.rs`): what a decision holds (up to 4 `keep` and 4 `avoid` lines of at most 200 bytes, on 1 to 8 files) and which of its lines a write reverses, compared by line content. Built: the stored events (`decided`, `decision_forgotten`, capability `standing_decisions`), `langspan decide`, `decisions` and `forget` by ID, and the hold at the pre-tool write hooks (edit tools and quoted heredocs, once per session, decision, file and line, coverage `denied_decision`, issue #863), and MCP `langspan_decide` and `langspan_decisions` (#864). On Claude Code, three runs where the agent was asked to add an avoided line were held, and the agent stopped and asked ([evidence](../evidence/decision-hold/README.md), #865). The condition above is still unmet: no run has yet shown an agent undoing a decision unprompted |
| B16 | `claim`: the next free number in a sequence (migrations, ADRs) | None | Built on 26 November 2026 as `reserve` ([ADR 0044](0044-reserved-numbers.md)). Removed on 24 December 2026 (0.71.0) |
| B17 | Typed intents (rename, add a parameter) with conflict prediction | `intent set` on paths with a summary | Built from issue #33 as typed parts of an intent, then removed on 24 December 2026 (0.71.0): 2 of 316 calls used them, and a peer is told of a rename or a changed signature when it is written |
| B18 | `plan_work`: work units split into independent groups, checked live | `plan WORKSPACE --units FILE` and MCP `langspan_plan_work`: groups by shared files and by a one-hop mention in the source index, with the files a live admission or intent holds; read-only ([usage](../usage/look-up-symbols-and-affected-files.md#split-planned-work-into-groups)) | Met on 28 November 2026: [ADR 0047](0047-coordinating-planned-work.md) measured 356 holds of ready tasks for a file overlap in two days of scripted scheduling |
| B19 | A queue of collided work to reconcile | `langspan swarm view` names each open refusal, held commit and landing that did not combine. The `collisions` and `collision resolve` commands were removed on 24 December 2026 | Extend the queue when measured collisions justify it |
| B20 | Typed refactor operations over definitions and call sites, and recipes | Removed on 23 December 2026: `refactor rename`, `add-parameter`, `move`, their recipes and the MCP tool `langspan_refactor`, built 28 and 29 November 2026 ([issue #36](https://github.com/Langspan/LangSpan.dev/issues/36), evidence in the Git history), had no recorded use | A run shows agents repeatedly breaking callers in a rename that their own edit tools could not do |
| C5 | Briefings that learn from hits and misses per repository | Fixed bounds and relevance rules ([ADR 0004](0004-automatic-peer-briefing.md)) | Hit and miss rates are measured |
| C11 | Worked examples from finished, tested tasks | Removed on 23 December 2026: examples kept at a passing check, their offer in briefings, `langspan example` and the MCP tool `langspan_examples`, built 28 and 29 November 2026 ([issue #48](https://github.com/Langspan/LangSpan.dev/issues/48), evidence in the Git history), were not shown to save steps to a first correct edit. Their three event types are still read from an earlier log and change nothing | A run shows that an offered example saves work |

**Amended 4 December 2026.** The swarm view lists refused writes and held commits
that need reconciliation (B19). An admitted retry settles the matching refusal.
Keep the original threshold for extending the queue. Revisit if the matching retry
leaves a collision open or measured demand exceeds what the view can show.

## Consequences

- The roadmap lists these rows as not built at launch, each pointing here. Public copy does not claim them.
- The core and its event schema stay smaller until there is evidence. Adding
  any of them later is an additive event type, within the version tolerance
  of [ADR 0015](0015-version-tolerance.md).

## Roadmap

These rows are on the public roadmap. They are worked on in the open after the first
release of `Langspan/LangSpan.dev`, by many agent sessions developing LangSpan with
LangSpan itself; the release does not wait for them. The "Revisit when" column says what would change each decision.
