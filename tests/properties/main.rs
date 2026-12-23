//! Property tests of fixed bugs (issue #764): each module states the general
//! property a closed bug violated and checks it over generated inputs.
//! [The evidence table](../../docs/evidence/bug-properties/README.md) maps
//! every closed bug to its property, or says why none applies.
//!
//! This binary holds the modules that test the crates' public API. A module
//! that tests code private to the `langspan` crate is compiled into the
//! library's tests instead, from a `#[cfg(test)] #[path]` module beside that
//! code (`attribution.rs`, `definitions.rs`, `mcp_frame.rs`, `reformat.rs`,
//! `shell.rs` and the files in `terminal/`). Every module's failing cases are
//! saved under `proptest-regressions/properties/` and replayed first on later
//! runs.

mod core_area;
mod core_bugs;
#[allow(dead_code)]
mod generators;
mod hook_payloads;
mod hosts;
mod hosts_bugs;
mod install;
mod interfaces;
mod protocol;
mod redact;
mod shell_edits;
mod terminal;
mod wire_requests;
