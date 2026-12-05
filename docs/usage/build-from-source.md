# Build from source

**For:** developers who build `langspan` from this repository instead of
installing a release.
**Covers:** the release build, the development checks and what the validation
record shows.
**Before you start:** Rust's installed toolchain manager and a C compiler for
bundled SQLite and Tree-sitter grammars. The repository pins Rust 1.100.0 and
commits the dependency lockfile.

## Build the binary

```sh
cargo build --workspace --release --locked
./target/release/langspan --help
```

## Run the development checks

```sh
cargo install --locked cargo-deny --version 0.22.1
cargo install --locked cargo-machete --version 0.10.1
sh scripts/check.sh
```

```mermaid
flowchart LR
    Check["scripts/check.sh"] -->|"runs"| Fmt["Format and lint"]
    Check -->|"runs"| Tests["Core, SQLite, socket, CLI and MCP tests"]
    Check -->|"builds"| Rel["Release binary"]
    Check -->|"runs"| Deny["cargo deny against deny.toml"]
```

*Figure 1. `scripts/check.sh` formats, lints, tests, builds the release binary
and checks dependencies.*

| Step | What it checks |
| --- | --- |
| Format and lint | Formatting and lints. |
| Tests | The core tests and the real SQLite, socket, CLI and MCP tests. |
| Release build | That the release binary builds. |
| `cargo deny` | Dependencies against `deny.toml`: advisories, licences, bans and sources. |

To check another coordinator, run `langspan conformance run VECTORS -- ADAPTER`
with your vector directory and adapter executable. The suite starts one
adapter per vector and allows ten seconds per reply. On Unix, killing the
suite also stops the adapter and its helpers in the same process group.
See the [adapter protocol](../protocol/README.md#conformance-suite).

## Limits

| Limit | Detail |
| --- | --- |
| Permission | The integration suite needs permission to bind a Unix socket. |
| Platforms | Build and test passes are recorded on Linux and macOS arm64. |
| Process probing | Linux only. |
| Windows | The transport is not implemented. |

The [validation record](../IMPLEMENTATION_STATUS.md) distinguishes observed
passes, blocked runs and host acceptance. Exact commands live in
[engineering practice](../engineering.md).

## Check that it worked

`./target/release/langspan --help` prints the command list, and
`sh scripts/check.sh` ends without a failure.

## Next steps

- [Start the coordinator](start-the-coordinator.md)
- [Set up in one command](set-up-in-one-command.md)
