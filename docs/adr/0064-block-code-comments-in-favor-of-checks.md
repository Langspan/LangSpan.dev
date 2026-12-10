# ADR 0064: Block code comments in favor of checks

**Status:** Accepted (4 December 2026, by the owner). Adopts the comment
policy from Lauren Tan's talk *All Code Is Slop (Except Mine)*
([SRC-017](../engineering/sources.md#registry)). Replaces the exception for
comments that the [engineering standard](../engineering-standard.md#every-failure-leaves-a-permanent-defense)
made earlier the same day.

## Context

Agents copy what they find in the codebase. A comment that justifies a
workaround, such as a timer that hides an ordering conflict, teaches the
next agent to write the same workaround. A comment can't fail a build, so
it also can't stop the mistake it describes. Lauren Tan reports that her
team blocks about 99% of comments and replaces them with lint errors that
tell the agent how to fix the root cause. She reports these results for
her team's codebase: 3,000 pull requests a month by her and 11,000 by the
team, 227 contributors in October, about 0.5% of pull requests reverted, a
stable release every day and a faster app.

The owner decided on 4 December 2026 to adopt her policy in full, and
called her talk the most important source in LangSpan's engineering
knowledge. LangSpan's skill evaluations show agents loading a skill without
following it, which is the weakness of explanatory text that her order of
trust describes.

LangSpan's Rust code had about 8,200 ordinary comment lines and about 21,000
doc comment lines (`///` and `//!`) on 4 December 2026. Every crate's
manifest sets `publish = false`.

## Decision

Block ordinary code comments. The defense against a mistake is code, a
type, a check with an actionable diagnostic, or a test, never a comment.

The policy covers the Rust, JavaScript, TypeScript, Python and shell files
in this repository, tests included. Fixtures, fuzz corpora, vendored code
and `docs/evidence/` are outside it. A string that a program prints, such as
a script's usage text, is output, not a comment.

**Amended 4 December 2026.** We considered the transcript suggestion to keep
line-specific knowledge in a comment beside the code. The owner rejected that
exception. An ordinary comment can go stale while the build stays green, and
the next agent can copy the workaround it describes. Express the fact in a name or
type, or add a test or a diagnostic that fails when the assumption breaks. If
cleanup loses information these forms cannot carry, record the case for the
existing revisit criteria.
[Transcript source](https://www.tiktok.com/@thehypekevin/video/7705087504239627528)

### The allowlist

A check can recognize each of these from the text alone:

1. **`// SAFETY:` on an `unsafe` block.** The comment directly precedes the
   block and states why the operation is sound.
2. **A shebang** on a script's first line.
3. **A license header:** an `SPDX-License-Identifier:` line.
4. **A tool directive with its reason on the same line:**
   `# shellcheck disable=SC2086 # word splitting is the intent`,
   `// eslint-disable-next-line no-console -- prints the report`,
   `# noqa: E501 generated table`, or `# type: ignore[import]`, whose
   brackets name the error. A directive without a reason is an ordinary
   comment.
5. **A marker that one of LangSpan's own checks reads,** such as
   `// layer: application`, which `tools/gate-checks` uses for the module
   dependency rules. The marker is data, so it needs no reason.
6. **Doc comments on the public API of a crate published for others.** A
   crate counts as published when its `Cargo.toml` doesn't set
   `publish = false`. No crate qualifies today, so this item allows nothing
   yet. Doc comments in unpublished crates are ordinary comments.

Anything else is an ordinary comment.

### Enforcement

A ratchet in `tools/gate-checks` counts comment lines for each kind of
file and fails when a count exceeds its cap in
`scripts/ratchets/comments.tsv`. The caps only go down, as the other
ratchets' do. The diagnostic names each new comment's file and line and
tells the agent to say it in code instead: a clearer name, a type, a test
or a check whose failure says what to do. The
[development process](../development-process.md) describes the caps and how
to lower them. It excludes the `// layer:` markers of item 5.

The owner decided on 8 December 2026 that lint suppressions in test code get
a cap too: `scripts/ratchets/suppressions.tsv` keeps a `tests` row for the
`#[allow]` and `#[expect]` attributes in `tests/`, `benches/` and
`#[cfg(test)]` code, and for `#[cfg_attr(test, allow(...))]` or
`expect(...)` anywhere, apart from the per-crate production caps.

### Cleanup

The ratchet stops growth at once. Removal proceeds one module at a time:

1. Take one module and read each comment in it.
2. Delete a comment that restates the code.
3. For a comment that carries information, move the information: rename an
   item, introduce a type that makes the wrong state unrepresentable, add a
   test that fails when the stated assumption breaks, or add a check whose
   diagnostic says what to do.
4. Lower the caps in the same commit with
   `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten scripts/ratchets/comments.tsv`.

Each slice is one module, so it can be reviewed and reverted alone. A slice
changes no behavior; the existing tests must pass unchanged. Where a rule
in the docs requires a comment, such as the reason on a `slow_` test in
[the development process](../development-process.md), the slice that meets
that rule moves the reason into the test's name or an attribute and updates
the doc.

## Consequences

- Agents meet fewer workaround comments to copy, and each new fact about
  the code arrives as something a build can check.
- The doc comment and comment rule in
  [the writing style](../writing-style.md#code-comments-and-docstrings) now
  points here.
- Cleanup takes many slices. The ratchet keeps the count from growing while
  it proceeds.
- Information that no name, type, test or diagnostic can carry has no place
  in the code. Record such a case in the pull request that meets it.

## Revisit when

- A crate is published for others: decide its doc comment rule then.
- Three cleanup slices each record information that no name, type, test or
  diagnostic could carry, and the owner judges the loss material.
- A defect or revert is traced to information that a removed comment held
  and no replacement check covers.
