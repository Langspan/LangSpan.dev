---
name: rust-engineering
description: Choose Rust types, borrows, ownership and error boundaries for LangSpan implementations. Use when designing a Rust API, choosing what crosses a task or persistence boundary, or changing resource cleanup, cancellation or externally visible errors.
---

# Rust engineering

## Load

Use [the catalog](../../../docs/engineering/catalog.md) for EXE-007 (preserve behavior), VER-002 (independent oracle), ORG-003 (restricted APIs) and ORG-006 (code over comments: put the fact in a name, a type or a test). For a particular crate or adapter, open only the relevant section of the [implementation examples](references/boundaries.md).

## Protect first

Pick a caller that must distinguish two outcomes. Record how it can observe each one on the base revision. For an acquired resource, identify who still owns cleanup after an early return or a lost reply.

## Method

1. Choose the parameter from the work. Borrow a path or slice for a synchronous read. Move an owned value into a persisted event or spawned task. If an async job needs only a sequence range and path, extract those before spawning. Cloning the whole state can increase memory and couple the task to unrelated fields.
2. Parse untrusted values at the adapter. Encode decisions with distinct enum variants when callers must respond differently. Use a newtype when interchanging two values of the same primitive type would produce a valid but wrong operation. Keep existing wire tags and serialized values covered at the boundary.
3. Separate a valid empty result, an unknown record and an operation that failed. Carry the cause through the adapter. Propagate a fallible operation with `?` where the caller still gets the required cleanup, error code and retry identity.
4. Trace successful completion, interruption and failure through every owner. Identify who releases the lock, ends and joins work, or restores the terminal. Use explicit fallible completion for writes that must be acknowledged. A destructor cannot report a failed flush to the caller. `tokio::select!` drops the losing branch's future, so anything it held mid-operation is lost: make the branch cancel-safe or keep its state outside the future. Unverified until measured under [#1156](https://github.com/Langspan/LangSpan.dev/issues/1156).

## Tools

Use the workspace's [pinned checks](../../../docs/engineering.md#commands). Select the affected core and native consumer cases. For an added dependency, review enabled features with `cargo tree --locked -e features -i CRATE` and follow the [dependency review](../../../docs/dependencies.md).

## Examples

- `src/mcp.rs::ask` moves the request into a blocking task and keeps its identity for an error response. A lost acknowledgment can follow a successful mutation. Preserve the original identity on retry.
- A lease omitted from a bounded status response could be expired, completed, invalidated or never granted. Consult an authoritative observation for that specific lease before reporting its disposition. Exercise both a real transition and a never-granted ID. [Historical independent review](../../../benchmarks/skills/history/qualified/verification-review.md)

## Evidence and acceptance

Show the behavior of a real consumer, including its response to missing evidence. For cancellation, observe termination or restoration after interrupting the real adapter. Name each exercised case and any platform still untested.

## Continue, stop or escalate

Revisit the ownership or error design if a caller needs to reconstruct a private representation. Seek a contract decision before changing wire meaning, authority or retry semantics.

## Failure modes

Dropping a join handle can leave its task running. Mapping every database error to an empty read can turn a failed check into an admission. Deriving `Default` for a domain value can silently invent an outcome for an absent wire field. Struct fields drop in declaration order, so order a guard before or after the transaction it protects deliberately. Unverified until measured under #1156.
