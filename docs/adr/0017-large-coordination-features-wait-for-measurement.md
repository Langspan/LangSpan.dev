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
| B16 | `claim`: the next free number in a sequence (migrations, ADRs) | `reserve` takes the next number of a named counter ([ADR 0044](0044-reserved-numbers.md)) | Met on 26 November 2026: five pull requests took protocol versions 6 to 10. Sequences read from files wait on issue #32 |
| B17 | Typed intents (rename, add a parameter) with conflict prediction | `intent set` on paths with a summary, and up to 8 typed parts (`--kind rename\|change_signature\|remove\|move --symbol NAME [--to NAME]`, MCP `parts`; capability `intent_contracts`): a peer is told in its next briefing when its plan names the same symbol, or its recent files mention the name, by the index's name match. Informs only; without a finished scan the briefing says prediction is unavailable | Taken up at the owner's request before a run showed it; issue #33. The measurement is a retained run showing the second session waiting for, or adopting, the rename: not yet run on a host |
| B18 | `plan_work`: work units split into independent groups, checked live | `plan WORKSPACE --units FILE` and MCP `langspan_plan_work`: groups by shared files and by a one-hop mention in the source index, with the files a live admission or intent holds; read-only ([usage](../usage/look-up-symbols-and-affected-files.md#split-planned-work-into-groups)) | Met on 28 November 2026: [ADR 0047](0047-coordinating-planned-work.md) measured 356 holds of ready tasks for a file overlap in two days of scripted scheduling |
| B19 | A queue of collided work to reconcile | [Collisions](../feature-map.md#collisions), added since the original decision | Extend the queue when measured collisions justify it |
| B20 | Typed refactor operations over definitions and call sites, and recipes | Removed on 23 December 2026: `refactor rename`, `add-parameter`, `move`, their recipes and the MCP tool `langspan_refactor`, built 28 and 29 November 2026 ([issue #36](https://github.com/Langspan/LangSpan.dev/issues/36), [evidence](../evidence/typed-refactor/README.md)), had no recorded use | A run shows agents repeatedly breaking callers in a rename that their own edit tools could not do |
| C5 | Briefings that learn from hits and misses per repository | Fixed bounds and relevance rules ([ADR 0004](0004-automatic-peer-briefing.md)) | Hit and miss rates are measured |
| C11 | Worked examples from finished, tested tasks | The rules of what qualifies and what is offered, and the events that keep examples (`example_recorded`, `example_shown`, `example_retired`; capability `worked_examples`), in the core (`examples.rs`); recorded beside a passing working-tree check after a session's last write, with the definitions it wrote and their callees from the source index (`RecordCheckPrepared`); listed with whether each helper is still indexed as it was (`langspan example list`, MCP `langspan_examples`), retired (`langspan example retire`), and offered in one line after the code briefing at the prompt hook, once per session (`show_example`), never while stale, expired or a live peer's files; a retained Claude Code run (`docs/evidence/worked-examples`) shows the offer reaching a repeated task, not yet fewer steps | Taken up on 28 November 2026 at the owner's request, before a run showed it; issue #48 builds it in slices, and its retained run is the measurement |

**Amended 4 December 2026.** Collisions now lists refused writes and held commits
that need reconciliation (B19). An admitted retry settles the matching refusal.
Keep the original threshold for extending the queue. Revisit if the matching retry
leaves a collision open or measured demand exceeds what the view can show.
[Collisions](../feature-map.md#collisions)

## Consequences

- The roadmap lists these rows as not built at launch, each pointing here. Public copy does not claim them.
- The core and its event schema stay smaller until there is evidence. Adding
  any of them later is an additive event type, within the version tolerance
  of [ADR 0015](0015-version-tolerance.md).

## Roadmap

These rows are on the public roadmap. They are worked on in the open after the first
release of `Langspan/LangSpan.dev`, by many agent sessions developing LangSpan with
LangSpan itself; the release does not wait for them. The "Revisit when" column says what would change each decision.
