# Choose a boundary in LangSpan

## A report must leave admission responsive

Issue #581 concerned a long report holding the state owner while an agent waited for admission. Giving a worker the state owner's mutable store would spread write authority. Returning primitive SQL rows would transfer the snapshot rules to callers. The existing solution gives the worker a `ReportReader` with a read-only connection and a bounded busy wait. One transaction sees the report's snapshot. The owner still decides whether the request should be refused. Both paths use the same report calculation. [Reader implementation](../../../../src/store/report_reader.rs) · [single-writer decision](../../../../docs/adr/0001-local-coordination.md)

This is **single responsibility** at the level of what changes. Changing a report window belongs with report semantics. Changing host rendering belongs with its adapter. **Cohesion** keeps the window, snapshot and associated counts together. **Interface segregation** gives the reader just the capability it needs. **Information hiding** and **least knowledge** keep transaction order, schema and connection flags out of callers. **Module depth** is visible in how much a single operation lets the caller take for granted. Splitting its implementation into smaller files would change none of those obligations.

**Dependency inversion** keeps deterministic decision rules in the core. The shell supplies time and performs SQLite, filesystem and socket operations. **Composition** can connect a reader, the existing calculation and a renderer directly. Add a trait only when a real second implementation or boundary warrants it. **Locality of change** is testable as a design thought experiment. If retention changes, which callers must now learn the new storage representation? If only CLI formatting changes, why would a decision rule move?

Two independent checks distinguish these designs. The store tests attempt writes through the real reader and require SQLite to refuse. The integration test holds a report open and checks that an admission completes during that read. A read-only connection alone establishes no latency guarantee. [Reader checks](../../../../src/store/report_reader.rs) · [report integration cases](../../../../tests/report.rs)

## An active-status view and an individual lease answer different questions

A bounded summary lists active leases and aggregates closed ones. A consumer may instead need to know whether one admission under one owner completed, expired or was invalidated by restart. Keep those domain states distinguishable. An absent map entry also admits a never-granted ID, and a closure count can include a different lease. Preserve a way for the consumer to establish the exact transition before changing its data source or expectations.

For a proposed public operation, sketch what it returns for an active lease, a completed lease and an unknown ID. Use a typed result when it prevents callers collapsing those cases. Share the authoritative decision across adapters. A second source of truth arises if each caller infers disposition independently from omissions. A new query is one possible design. Reading existing exact events is another, provided the consumer handles incomplete history. Check changed behavior against the original contract and retained negative controls.

Six historical #1136 trial patches retained existing assertions and broke expiry or restart behavior. Two changed assertions so an admission never granted could pass as invalidated. This is evidence about those patches, separate from the merits of either interface. [Independent review and replay](../../../../benchmarks/skills/history/qualified/verification-review.md)

## Fitness checks and their limits

The existing root namespace ratchet can detect a new outward edge or larger public surface. A small method with a wide implicit contract still passes. Use a caller example and the second-change exercise to review coupling and depth.

The pure-core dependency check reads Cargo package metadata for all targets. In an archived checkout at `ec3b6f42`, adding the declaration below to the core manifest left the former test green on macOS. With the revised check the same fixture failed for an unexpected normal dependency on rusqlite. The unmodified manifest passed all three architecture tests. To reproduce in a disposable checkout, refresh its lockfile offline after injecting the declaration and run `cargo test --offline --locked -p langspan-core --test architecture` with the pinned toolchain. Restore the manifest and lockfile for the positive control. It also rejects moving the allowed development dependencies into a target-specific section. A check comparing only package names and kinds missed that change on Unix. This checks declared direct dependency identities, aliases, kinds and target selectors. It cannot establish purity of arbitrary Rust code.

```toml
[target.'cfg(target_os = "haiku")'.dependencies]
rusqlite = { version = "*", optional = true }
```

[Upstream source decisions](sources.md)
