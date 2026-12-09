# Rust implementation boundaries

## Tasks, cancellation and children

Returning an empty table for a killed listing could make a live process appear to have exited. For a new child-process path, account for pipe backpressure, a bounded read, timeout, kill and wait, including errors before the normal wait. Use the sampler's two named cases as an example on macOS: `a_failed_or_killed_listing_is_an_error_not_an_empty_table` and `a_listing_of_only_missing_processes_is_empty`.

## Wire and storage

At the MCP boundary, preserve the request ID and existing machine-readable error when adding human context. Use the existing tool result serializer and check the actual client-visible shape. A test that serializes just the core state cannot establish that shape. [rmcp 3.11.0](https://docs.rs/rmcp/3.11.0/rmcp/) · [Serde 1.0.229](https://docs.rs/serde/1.0.229/serde/)

## Terminal ownership

A terminal driver owns raw mode, alternate screen state and input. Trace initialization failures after each acquisition as well as normal quit and input disconnect. A widget test cannot exercise those exits. Issue #1101 reproduced a real disconnect that left Live running. Its protected PTY controller drains rendered output and tests ordinary quit independently. [Retained control](../../../../benchmarks/skills/history/corpus.md) · [Ratatui 0.30.2](https://docs.rs/ratatui/0.30.2/ratatui/) · [Crossterm 0.29.0](https://docs.rs/crossterm/0.29.0/crossterm/terminal/)

## Type and dependency decisions

A Rust newtype can distinguish a duration from a timestamp at compile time. Where wire consumers already expect a number, test the same serialized number, unit and overflow behavior before changing the internal type. Preserve a single validation boundary. A chain of wrappers that all accept any value adds conversions without enforcing a rule. [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/type-safety.html)

Keep OS-specific operations in their existing port. Inspect the current crate's lint policy and the existing platform adapter before proposing a dependency or unsafe interface. Check the direct and transitive features, advisory status, license and replacement cost. The workspace tracks its accepted dependencies and review gates centrally. [Dependency register](../../../../docs/dependencies.md) · [RustSec advisory database](https://rustsec.org/advisories/)

Source selection, licenses and permissions are recorded in the [upstream review](sources.md).
