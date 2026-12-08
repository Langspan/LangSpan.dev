# Rust implementation boundaries

Use the versions and features in the checkout's Cargo.toml and Cargo.lock. The links below match the versions inspected for this skill.

## Tasks, cancellation and children

In `src/daemon/connection.rs::chain_links`, extract two sequence numbers and an owned path before starting a blocking SQLite read. This releases the borrow of the event page and keeps the database handle in the blocking task. A dropped Tokio join handle detaches work. Aborting an already running blocking closure cannot interrupt it. When a timeout must bound real work, put the deadline on its I/O or implement an observed shutdown path in the worker. Check what happens when the caller disappears immediately after dispatch. [Tokio 1.54.1 join handles](https://docs.rs/tokio/1.54.1/tokio/task/struct.JoinHandle.html) · [Blocking tasks](https://docs.rs/tokio/1.54.1/tokio/task/fn.spawn_blocking.html)

The macOS process sampler in `src/process.rs` distinguishes a valid empty process listing from a killed listing. Returning an empty table on both paths could make a live process appear to have exited. For a new child-process path, account for pipe backpressure, a bounded read, timeout, kill and wait, including errors before the normal wait. Use the sampler's two named cases as an example on macOS: `a_failed_or_killed_listing_is_an_error_not_an_empty_table` and `a_listing_of_only_missing_processes_is_empty`.

## Wire and storage

At the MCP boundary, distinguish a transport or join failure from a daemon response that records a refusal. Preserve the request ID and existing machine-readable error when adding human context. Use the existing tool result serializer and check the actual client-visible shape. A test that serializes just the core state cannot establish that shape. [rmcp 3.12.0](https://docs.rs/rmcp/3.12.0/rmcp/) · [Serde 1.0.229](https://docs.rs/serde/1.0.229/serde/)

In `src/store/replay.rs`, a receipt query can find a row, find no row, or fail to read the database. Use `OptionalExtension::optional` for the no-row case and propagate SQL errors. A found receipt whose old payload cannot be decoded has its own outcome. Treating either error as absence would allow a retry to repeat work. Exercise replay from an existing store in `tests/golden_stores.rs`. For transactional changes, include an interrupted write, reopen a disposable database, then check both durable effects and receipt identity. [rusqlite 0.43.0](https://docs.rs/rusqlite/0.43.0/rusqlite/trait.OptionalExtension.html) · [SQLite transactions](https://sqlite.org/lang_transaction.html)

## Terminal ownership

A terminal driver owns raw mode, alternate screen state and input. Trace initialization failures after each acquisition as well as normal quit and input disconnect. A widget test cannot exercise those exits. Issue #1101 reproduced a real disconnect that left Live running. Its protected PTY controller drains rendered output and tests ordinary quit independently. [Retained control](../../../../benchmarks/skills/history/corpus.md) · [Ratatui 0.30.2](https://docs.rs/ratatui/0.30.2/ratatui/) · [Crossterm 0.29.0](https://docs.rs/crossterm/0.29.0/crossterm/terminal/)

## Type and dependency decisions

A Rust newtype can distinguish a duration from a timestamp at compile time. Where wire consumers already expect a number, test the same serialized number, unit and overflow behavior before changing the internal type. Preserve a single validation boundary. A chain of wrappers that all accept any value adds conversions without enforcing a rule. [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/type-safety.html)

Keep OS-specific operations in their existing port. Inspect the current crate's lint policy and the existing platform adapter before proposing a dependency or unsafe interface. Check the direct and transitive features, advisory status, license and replacement cost. The workspace tracks its accepted dependencies and review gates centrally. [Dependency register](../../../../docs/dependencies.md) · [RustSec advisory database](https://rustsec.org/advisories/)

Source selection, licenses and permissions are recorded in the [upstream review](sources.md).
