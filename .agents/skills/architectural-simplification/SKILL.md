---
name: architectural-simplification
description: Remove code, state or coupling from LangSpan while keeping every supported behavior. Use when asked to delete or halve code, simplify a module, merge duplicate implementations, reduce dependencies or state, or pay down architectural debt, such as "delete half the codebase without breaking anything".
---

# Architectural simplification

Before removing code, measure its footprint and run the affected contract
checks. After the last deletion, run those checks on the final tree and
measure the same footprint again. An intervening edit makes the earlier
verification stale.

## Load

From the [catalog](../../../docs/engineering/catalog.md): EXE-001 Ambitious
objectives, EXE-003 Empirical verification, EXE-006 Architectural leverage,
EXE-007 Constraint preservation, VER-002 to VER-011, ORG-002 Codebase as the
prompt, and the design rules in
[engineering practice](../../../docs/engineering.md#design) (DRY, KISS, YAGNI,
ports and adapters, one contract). Load `behavioral-equivalence` for the
comparison itself.

## Protect first

- List the supported contracts: CLI commands and output, MCP tools, hook
  replies, wire versions, stored schemas and refusals.
- Freeze the reference: pin the base revision and keep `tests/cli_golden.rs`,
  `tests/cli_transcript.rs`, `tests/protocol.rs` and the byte vectors in
  `tests/outcome_vectors.rs`, `tests/command_vectors.rs` and
  `tests/event_vectors.rs` unchanged.
- Read [what must not be split](../../../docs/engineering-standard.md#what-must-not-be-split)
  before merging or moving anything.

## Method

1. **Define the measurement scope** and one command to count it, such as the
   production group of `python3 -I -B benchmarks/source-footprint/count.py
   REV`. Count the base and the candidate the same way.
2. **Inventory** modules, call paths, duplicate implementations, state owners,
   options nobody uses and dependencies `cargo machete` flags.
3. **Find removable categories:** a second implementation of one rule, an
   adapter with one caller, a compatibility path for a version nobody sends,
   or dead options. Compare designs before choosing one.
4. **Remove in reviewable steps.** Each step keeps the build, the tests and
   the ratchets (`python3 -I -B scripts/ratchets.py --check .`) green.
5. **Compare behavior** against the pinned reference after each step, with
   the `behavioral-equivalence` method.
6. **Record** the size change, the rejected options and any intentional
   behavior change, which needs an ADR or the owner's approval.

## Tools

- `python3 -I -B benchmarks/source-footprint/count.py REV`: physical lines at a
  revision, split into production, verification and other groups. It needs
  the Python `tree_sitter` and `tree_sitter_rust` packages; state the groups
  you compare.
- `python3 -I -B scripts/ratchets.py --check .`: size, coupling and public
  surface.
- `cargo machete`: unused dependencies.
- `python3 -I -B scripts/test-integrity.py diff`: what the change did to the
  tests.

## Examples

- Good: two CLI paths format the same outcome. Routing both through the one
  formatter removes 600 lines, and the transcript and vector tests pass
  unchanged.
- Bad: deleting a rarely used command to hit a line-count target.
- Bad: deleting the tests that covered the removed code and counting them as
  savings.

## Evidence and acceptance

- Same-scope size or complexity before and after.
- Unchanged protected checks passing on the candidate, and the native-host
  and contract tests that cover the touched paths.
- A reviewer who checks the deletions for unsupported behavior changes.

## Continue, stop or escalate

- Continue to the next category while the checks hold.
- Stop at a contract you can't preserve, and report it instead of removing it.
- Escalate a removal that changes supported behavior, a wire version or a
  public command: it needs an ADR.

## Failure modes

- Counting differently before and after.
- A refactor mixed with behavior changes in one commit.
- A new abstraction introduced to delete two lines.
- "No test failed" offered as proof when no test covered the path.
