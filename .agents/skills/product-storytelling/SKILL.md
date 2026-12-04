---
name: product-storytelling
description: Tell a true, evidence-backed story about LangSpan for a demo, launch, release note, case study, video or the website. Use when asked to write or structure a product story, demo script, announcement, field note or recording, or to explain an outcome to people outside the team.
---

# Product storytelling

A story starts with a problem the reader knows, keeps a real question open,
and ends on evidence the reader can check. Nothing in it claims more than
the recording shows.

## Load

From the [catalog](../../../docs/engineering/catalog.md): STO-001 Stop → Stay →
Feel → Finish → Send, TUI-004 Causal storytelling, TUI-006 Authentic
demonstrations, UX-003, UX-007, UX-008 and REV-009. Follow
[the positioning](../../../docs/positioning.md) and
[the writing style](../../../docs/writing-style.md).

## Protect first

- Separate evidence stays separate. A held edit and an unrelated release are
  two stories, not one cause and effect.
- Label simulated or replayed input. Keep private data and session links out.

## Method

1. **Name the audience** and the problem they recognize.
2. **Choose a real recorded sequence** and keep its provenance: version,
   command, date and what was edited or cropped.
3. **Structure it:**
   - Stop: open on the recognizable problem, such as two agents touching
     the same code.
   - Stay: pose the real question, such as whether the second edit will
     overwrite the first.
   - Feel: make the consequence concrete.
   - Finish: show the outcome and how it was established.
   - Send: give a takeaway and evidence the reader can share.
4. **Map every claim to its source,** and cut a claim without one.
5. **Make it readable** at phone width, with motion reduced and in plain
   words.

## Tools

- The recording tools in the website repository, and VHS or `tmux` for
  terminal recordings of the real binary.
- `docs/positioning.md` for what may be claimed, and `docs/claims.json` with
  `scripts/claims.py` for public numbers.

## Examples

- Good: "Held, re-read, saved", with the final file shown, and the recording
  labeled with its version and date.
- Bad: a held-edit clip followed by a release graph, implying one caused the
  other.

## Evidence and acceptance

- A claim-to-source table for the piece.
- A new viewer can say what happened, why it mattered and what supports the
  ending.

## Continue, stop or escalate

- Escalate any public claim the evidence doesn't support, and any use of
  customer or private data.

## Failure modes

- A feature list instead of a problem.
- Activity presented as value.
- An ending with nothing the reader can check.
