# Maintaining the engineering knowledge

How to add what LangSpan learns, so every source can be traced through to the
check and the evaluation that hold it:

source → principle → rule → skill → verification → enforcement → evaluation.

[`scripts/knowledge-check.py`](../../scripts/knowledge-check.py) checks that
chain, skill frontmatter, sections, size and links, and rewrites the
[coverage matrix](coverage.md). This page keeps only what it can't check.

For a source-level comparison, use the [December semantic audit](semantic-audit.md). It distinguishes methodological preservation, executable enforcement and observed agent behavior.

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

The skills live once, in `.agents/skills/`. Codex, Cursor, Gemini CLI,
Antigravity and GitHub Copilot document that they read that directory; only
Claude Code has been checked here, through the links below. Claude Code reads only
`.claude/skills/`, so each skill has a relative link there:
`.claude/skills/NAME` points to `../../.agents/skills/NAME`.

Each host decides from a skill's `description` whether to load it, so the
description names the task and the moment it applies. A description isn't
proof that a host loads the skill: [the skill benchmark](../../benchmarks/skills/README.md)
measures it. Cursor and Copilot also read `.claude/skills/` and may list a
skill twice; that is untested.

Give the description one trigger for each distinct case the skill handles.
Synonyms for one case cost context on every turn and add no reach. In the
description and the body, state the behavior you want instead of a ban: a
prohibition names the unwanted behavior and keeps it in view. Keep a ban
only for a guardrail with no positive form, next to the behavior you want.

## Add a source

1. Add a row to the [registry](sources.md#registry) with a new ID, the link,
   the date and its status. Deduplicate by content, not by title.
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
2. Otherwise, add a row to the table that fits in the
   [engineering standard](../engineering-standard.md), with the acceptance
   criterion. The criterion names the check that enforces it, or starts with
   "Convention:" and says why a person must judge it.
3. Add a row to the [catalog](catalog.md#principles) with the next free ID in
   its group, and name the ID in every skill that should apply it.

Never reuse an ID. To retire a principle, mark it superseded in the catalog
and name its replacement.

## Add or change a skill

1. Start from a task the existing skills handle badly, shown by an
   evaluation case that fails. Write the case first.
2. Create `.agents/skills/NAME/SKILL.md`, link it from `.claude/skills/NAME`
   and add it to the catalog; run the knowledge check until it passes.
3. For a routing change, compare discovery on main and the branch. For a
   change to engineering behavior, use the [outcomes harness](../../benchmarks/skills/outcomes/README.md).
   Freeze the workload, acceptance checks and budget before the first measured
   trial. Include unsuccessful attempts, resource costs and any outcomes the
   baseline already achieves in the pull request.

## Lessons from corrections

Use [compounding](../../.agents/skills/compounding/SKILL.md) to choose the
defense. For an owner correction, link the dated entry in `docs/lessons.md`
to that defense. If the correction changes a method, add an evaluation case
for the skill that owns it.
