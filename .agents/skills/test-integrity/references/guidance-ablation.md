# Test guidance by ablation

Guidance is a rule in `AGENTS.md` or `CLAUDE.md`, a skill, or a prompt line.
It earns its place only if the agent does better with it than without it, by
more than the run-to-run noise. Reading a line can't show that, because every
line looks useful when read (EXE-003, VER-007). The source is SRC-012. Its
figures are Uber's and the creator's, as reported, and none is a LangSpan
result.

## The test

1. Take real prompts from real sessions. Run each in a clean environment
   twice, with the guidance and without it.
2. Decide the winner with the protected acceptance criteria where there are
   tests. Where a judge decides, the judge isn't told which arm had the
   guidance.
3. Run identical pairs, the A/A control, to find the noise floor: the same
   setup twice doesn't split 50-50. Count guidance as helping only when it
   beats that floor, and report the floor with every result. The
   [outcomes protocol](../../../../benchmarks/skills/outcomes/protocol.md#noise-floor)
   fixes how.
4. Record, separately for each run, whether the skill loaded, whether its
   own checker ran, and whether the task passed the protected check. A
   skill's checker can pass while the outcome doesn't change: in one test the
   agent ignored a design skill's recommended palette on every run (SRC-034).
5. For a remembered fact or rule, put the fact behind a later decision and
   record when the host supplied it and what the agent did next. Saved is not
   read: on one machine 19 of over 355 sessions opened a memory file while 80
   wrote one (SRC-030).
6. Keep failed and incomplete runs. A line absorbed by the model, within the
   floor, isn't proof it does nothing: it is only no longer shown to help.

## What to keep

- **What the agent can't see from the repository:** a legacy service the code
  never references, a constraint of the owner's machine, a decision not in a
  file. This repository's [constraints](../../../../AGENTS.md) are that kind.
- **Irreversible-action rules as deny rules,** not sentences. If a mistake
  can't be taken back, such as deleting uncommitted work or printing a
  secret, a file's prose isn't enough: `.claude/settings.json` already denies
  force pushes, `--no-verify` and reading secret files, and those rules are
  checked before the command runs. They are not a security boundary
  (`CLAUDE.md` says so).
- **Lines that win a with/without test above the noise floor.**

## What to cut

- What the repository already shows: the stack, the layout, the test
  command, a convention a linter enforces. Turn a rule that can be a check
  into a check (the engineering standard's "each principle needs
  enforcement").
- A line written to correct an older model. As reported, newer models read
  `NEVER` and `IMPORTANT` literally and may follow them where they don't
  apply, adding tool calls and worse results. Prefer a plain reason to
  capitals, and the wanted behavior to a ban, as
  [maintaining the knowledge](../../../../docs/engineering/maintaining.md#how-hosts-find-the-skills)
  says.

## Before you cut a line

Chesterton's fence: find the prompt that made the line necessary, or write
one where the line should matter. Rerun it without the line. Cut it only if
the result stays within the floor. Record the prompt with the change.

## Skills

- A skill that never fires is no skill. The routing benchmark
  (`benchmarks/skills`) measures whether a skill is chosen; ablation measures
  whether it helps once chosen. Both are needed.
- Keep a skill body under about 500 lines and put detail in linked files, as
  [maintaining the knowledge](../../../../docs/engineering/maintaining.md#add-or-change-a-skill)
  says. Move a step that runs the same every time into a script.
- As reported by Uber, the kinds that kept winning handed the agent something
  from inside the company (documents, internal sites, the data warehouse);
  four kinds that do what a good agent already does, such as code search,
  landed inside the noise. That tells you where to look, not the answer:
  two internal-data kinds also landed in the noise.

## Failure modes

- Reading a line and judging it by how useful it sounds.
- One run per arm, with no A/A pair.
- A judge that knows which arm had the guidance.
- Cutting a line before finding what it was for.
- Counting a skill that never fires as a skill that helps.
