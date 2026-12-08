# Maintaining the engineering knowledge

source → principle → rule → skill → verification → enforcement → evaluation.

## Where each kind of knowledge lives

Put each fact in one place and link to it from the others.

| Kind | Where | Loaded |
| --- | --- | --- |
| Non-negotiable constraints and routing | `AGENTS.md` (and `CLAUDE.md`, which imports it) | Every turn, so keep it short. |
| Priorities, the improvement loop and the index | [the catalog](catalog.md) | When a skill or a reader follows the link. |
| Principles, with their acceptance criteria | [the engineering standard](../engineering-standard.md) and [engineering practice](../engineering.md) | On demand. |
| Methods for a kind of task | `.agents/skills/NAME/SKILL.md` | When the task matches the skill's description. |
| Detailed references for one skill | `.agents/skills/NAME/references/` | When the skill links to them. |
| Deterministic tools | `scripts/`, such as `scripts/test-integrity.py` | When a skill runs them. |
| Sources and reported figures | [the source registry](sources.md) | On demand. |
| Evaluations | `benchmarks/skills/` | When someone measures the skills. |

## How hosts find the skills

The skills live once, in `.agents/skills/`.

Each host decides from a skill's `description` whether to load it, so the
description names the task and the moment it applies. A description isn't
proof that a host loads the skill: [the skill benchmark](../../benchmarks/skills/README.md)
measures it.

Give the description one trigger for each distinct case the skill handles.
Synonyms for one case cost context on every turn and add no reach. In the
description and the body, state the behavior you want instead of a ban: a
prohibition names the unwanted behavior and keeps it in view. Keep a ban
only for a guardrail with no positive form, next to the behavior you want.

## Add a source

1. Deduplicate sources by content, not by title.
2. Extract every distinct principle, technique, example, number, caveat and
   exception. Keep the source's terms, and mark what is a recommendation and
   what is an observation.
3. Put a reported figure under [reported figures](sources.md#reported-figures),
   labeled as reported.
4. For an outside skill or tool, add a row to
   [outside resources](sources.md#outside-resources) with its license and a
   verdict: adopt, adapt, reference or reject. Copy text only under a license
   that allows it, and never from CC-BY-SA or unlicensed sources into
   Apache-2.0 files.

## Add or change a principle

1. Reuse an existing principle when the idea is the same; add an example to
   it instead of a second definition.
2. Every principle's acceptance criterion in the
   [engineering standard](../engineering-standard.md) names the check that
   enforces it, or starts with "Convention:" and says why a person must judge it.

When retiring a principle, name its replacement.

## Add or change a skill

1. Start from a task the existing skills handle badly, shown by an
   evaluation case that fails. Write the case first.
2. For a routing change, compare discovery on main and the branch.
   Freeze the workload, acceptance checks and budget before the first measured
   trial. Include unsuccessful attempts, resource costs and any outcomes the
   baseline already achieves in the pull request.

## Lessons from corrections

For an owner correction, link the dated entry in `docs/lessons.md` to its
defense. If the correction changes a method, add an evaluation case for the
skill that owns it.
