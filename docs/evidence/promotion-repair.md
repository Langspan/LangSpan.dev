# Promotion repair replay

Promotion and its repair were removed on 23 December 2026. This page records what the last
version with them did.

On December 3, 2026 UTC, Rust 1.100.0 for `aarch64-unknown-linux-gnu`
compiled the two-crate fixture from `tests/promote_repair.rs` in the local
`rust:1.100.0` image, with networking disabled. The image ID was
`sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254`.

The first crate defined a `pub(crate) State.workspaces` field and a public
accessor. The second crate read `state.workspaces`. The compiler exited 1
and reported E0616 for the private field
at `src/daemon/prepare.rs:1:40`. Changing that expression to
`state.workspaces()` made the compiler exit 0.

The fixture reduces the failure in promotion #1039 and its repair in #1041
to the affected Rust visibility rule. It does not compile the historical
repository snapshots or rerun their GitHub workflows. The CLI regression
uses a real coordinator, local Git repositories and the host Rust compiler.
A stand-in for `gh` supplies the required-check names, hosted job results,
job log, pull request responses and merge result for the #1039, #1040 and
#1041 sequence. Its notification and verification timings belong to that
replay.
