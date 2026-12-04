---
name: behavioral-equivalence
description: Prove that a rewrite, port, refactor, migration or optimization of LangSpan code keeps the same observable behavior. Use when asked to make something safe to rewrite, port a subsystem, migrate storage or a wire format, refactor without changing behavior, or compare a new implementation against the old one.
---

# Behavioral equivalence

Pin the old behavior first, then compare the new code to it on the same
inputs. Agreement is evidence, not proof, and equivalence to a wrong
reference is still wrong.

## Load

From the [catalog](../../../docs/engineering/catalog.md): VER-002 to VER-011,
EXE-007 Constraint preservation, REV-005 Evidence-bound verification, REV-007
Independent verification and REV-008 Human accountability.

## Protect first

- Pin the reference revision and record its commit.
- List the supported contracts and every behavior change you intend.
  Each intended change needs an independent expected result and approval.
- Keep the golden files, protocol vectors and acceptance checks unchanged.
  Never edit the oracle to fit the candidate.

## Method

1. **Characterize** the reference: run it on representative and real inputs,
   such as recorded native sessions, CLI transcripts and stored states, and
   keep the outputs before you change anything.
2. **Run the candidate** on the same inputs, state histories and generated
   schedules.
3. **Compare** externally meaningful behavior: output, exit codes, errors,
   side effects, stored data and refusals. Normalize only fields the contract
   allows to vary, such as timestamps. Compare the reference with itself
   first: what differs there is noise, and each ignored field needs a reason.
   A shadow path must not repeat an external effect, such as a charge or a
   push.
4. **Classify every divergence:** a defect in the candidate, an intended
   change, unsupported input or unknown. Keep refused cases; they are not
   passes.
5. **Guard against shared faults.** Name the code the reference and the
   candidate share, and add an independent specification, an invariant or a
   third implementation. Keep one case whose expected value comes from the
   source record, and swap two valid IDs to check the comparison fails:
   well-formed data that two consumers agree on can still describe the wrong
   record.
6. **Fuzz** where the input space is large (`fuzz/README.md`), and keep
   minimized counterexamples.
7. **Mutate** meaningful parts of the candidate and inspect surviving
   mutations.
8. **Keep candidates disposable.** A candidate that fails its thresholds is
   rejected, however much work it took.

## Tools

Changing a shared response or an admission lifecycle? Map what each consumer can prove with the [lease contract example](references/lease-consumers.md).

- `tests/outcome_vectors.rs`, `tests/command_vectors.rs` and
  `tests/event_vectors.rs` pin wire bytes; `tests/protocol.rs` checks each
  protocol version's shape; `tests/cli_golden.rs` pins help and usage text.
  `tests/cli_transcript.rs` checks what output must contain, not its bytes.
- `git worktree add --detach DIR REV` for the pinned reference.
- `proptest`, already a dependency, for generated inputs; `cargo +nightly
  fuzz run TARGET` for the fuzz targets in `fuzz/`.
- `cargo mutants`, if installed, for mutations; otherwise break the code by
  hand in a scratch copy.
- `python3 -I -B scripts/test-integrity.py diff`.

## Examples

- Good: before moving the outcome encoder, the bytes of every `Outcome` are
  pinned by `tests/outcome_vectors.rs`. After the move the same vectors pass
  with no changed bytes, and `tests/cli_transcript.rs` still passes.
- Bad: porting the code and its tests together, then reporting that the new
  tests pass.
- A source reports about 98% of ported tests passing while only about a
  quarter of real requests matched the reference. Keep the test and request
  denominators separate. Agreement can mask a shared faulty decoder. Feed a
  fixed wire example with an independently specified outcome to both paths,
  and preserve a detected mismatch and any refused input in the ledger.

## Evidence and acceptance

- The reference revision and the inputs used.
- Counts of same, refused and different results, and each divergence
  classified.
- The protected checks, unchanged and passing, and mutation results.

## Continue, stop or escalate

- Continue until every divergence is classified.
- Stop and reject the candidate when a defect can't be fixed within budget.
- Escalate every intended behavior change to the owner, with its evidence.
- Keep a port proportionate: compare on realistic inputs and list exotic divergences in the notes rather than chasing them all. Unverified until measured under [#1156](https://github.com/Langspan/LangSpan.dev/issues/1156).

## Failure modes

- Changing tests and code in the same step.
- Comparing different workloads.
- Normalizing away a real difference.
- Treating "refused" as "same".
