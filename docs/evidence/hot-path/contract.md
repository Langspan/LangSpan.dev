# Prompt latency and source footprint

The baseline is trunk at `b65d3f87017169ce0c6fc74cb543a91f991779b5`. The primary operation is a fresh CLI process handling a numbered or unnumbered prompt with a running coordinator. The measured workload uses an unnumbered Claude Code `UserPromptSubmit`. Its reply can change the next action a developer takes. The earlier hot-path measurements put this among the slowest routine calls. Results for this adapter apply to this path. A blocked status on a long-lived store is tracked separately in #888.

## Behavior and timing

A prompt must give the same briefing, visible admissions, and refusal behavior for equivalent state. A reply acknowledging a write must survive a process restart. A retry must preserve both the original result and detection of a different command using the same ID. Generation and expiry still bound an admission. Preserve framing and capability negotiation across the supported wire versions, and the store migration contract. Compare synthetic CLI stdout, stderr, exit status and resulting event/receipt state. Time, root paths and generated identifiers may be normalized while preserving ordering and identity relationships.

Use the existing 20,000-file Git fixture, with 300 dirty files and 20 peers. Check that the peers actually hold admissions. Time one real hook from spawn through exit. Check its diagnostic for each call and retain the timings of timeouts. Keep release compiler, flags, Git, machine and initial setup matched. Warm means an already serving coordinator. Measure its restart-to-ready time and the first prompt after that separately. Disk caches are uncontrolled. Record the cost of process startup separately.

Use 20 rounds for diagnosis. For a candidate, reverse the order in a second paired block and collect at least 50 pairs per block. Retain the raw times, load, binary digests, timeout counts and Hyperfine export. Profile the process tree with Samply. Report median elapsed time and the absolute change. No p99 is claimed by this design. A failed call has no successful-operation speedup.

## Source footprint

Count physical newline characters in Git blobs at the measured commit. Include all supported platforms. Attribute Rust items gated solely to tests, and their external modules, to verification. Include shipped Rust, embedded dashboard JS/CSS/HTML, installed skill and guidance text, the TypeScript client's implementation and package metadata, the installer, npm launcher, plugin registration and formula sources. The census script that held the path rules was removed; see git history at 08735333. Track assets and lockfiles outside the product source figure. Review new product paths at each comparison. A moved implementation, minification, deleting verification, generated replacement or new dependency earns no deletion credit.

At this revision, the repository-wide denominator is **137,402** lines. The separate #763 series covers 156,116 physical Rust lines in 339 files, including test code in those files. The census assigns 190,138 physical lines to verification, including 24,004 lines in otherwise mixed Rust files. Its standalone tooling category contains 8,171 physical lines. Cargo.lock contains 146 external package versions across all targets and development dependencies. The default product's normal dependency graph across all targets contains 123 external package versions and four workspace crates. These counts establish the baseline. No source reduction has been measured.

The census ran from the repository root with Python, tree-sitter 0.27.0 and tree-sitter-rust 0.24.2. Its script was removed; see git history at 08735333.

```sh
git grep -c '^source = ' b65d3f87 -- Cargo.lock
cargo tree --locked -p langspan --edges normal --target all --no-dedupe --prefix none --format '{p}' | sed -E 's/ \(.*$//' | sort -u
```

## Historical scope

At the cutoff, 1,049 commits were reachable from the baseline, 993 of them non-merge. The 156 frozen origin refs reached 1,736 distinct commits. A subject search marked 256 baseline ancestors and 334 changed the selected integration test paths, with 477 in their union. The other ancestors remain in scope. The available GitHub issue snapshot contained 562 issues across all labels and states. Of those, 87 closed and four open issues carried the bug label. There were 661 failed workflow runs. Commits and failed runs can cover many bugs, duplicates or infrastructure problems. None of those counts estimates the number of distinct bugs. Start with both sides of changes in source and tests, the actual inputs, job steps and logs when retained. Include issues without bug labels. A trace-type histogram from a read-only copy of the deployment covered 432,813 events, including 2,342 recorded prompts. Event counts do not measure elapsed time or all host invocations.

Record the broken parent, fixed revision, executable oracle, concrete case, generated cases, mutation outcomes and integration requirements per confirmed cause. Keep missing logs or reports, duplicate patches, superseded behaviors and unresolved items visible. Label randomized checks, bounded exhaustive checks and proofs separately.
