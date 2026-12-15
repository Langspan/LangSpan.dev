# Implementation dependencies

These entries cover the first local coordination slice. Versions and transitive
packages are pinned in `Cargo.lock`; the compiler is pinned in
`rust-toolchain.toml`. Dependency code is linked under its own license; no implementation code
from another coordination tool is copied.

| Dependency | Purpose | License | Size / scope | Why use it; replacement path |
| --- | --- | --- | --- | --- |
| `toml` =1.2.1 | Read Codex hook trust records from the user's config | MIT OR Apache-2.0 | Parsing uses `toml_parser`, `toml_datetime`, `serde_spanned` and `winnow`. The lockfile includes `toml_writer`. Release footprint is unmeasured. | Quoted table keys and escapes need a TOML parser. Another parser can deserialize the same hook state fields in doctor. |
| `serde` 1.0.230 | Typed, versioned JSON contracts and persisted events | MIT OR Apache-2.0 | Derive macros plus serialization traits; release footprint not measured yet | Hand-written parsing increases contract drift; another serializer could replace the adapter and derives. |
| `serde_json` 1.0.157, `preserve_order` | Bounded JSON messages and SQLite event/receipt encoding; `preserve_order` keeps a user's key order when hook installation rewrites their settings file | MIT OR Apache-2.0 | JSON parser/encoder. The feature links `indexmap` and `foldhash`, which were already in the lockfile through other dependencies; release footprint not measured yet | Keeps one encoding for all surfaces; replace behind the protocol and store adapters. |
| `proptest` 1.12.0, dev-only, `std` feature only | Property tests over generated inputs: the core's `decide` and `apply` over command sequences ([issue #336](https://github.com/Langspan/LangSpan.dev/issues/336)), and the redactor, the Codex patch parser and the shell tokenizer ([issue #337](https://github.com/Langspan/LangSpan.dev/issues/337)) | MIT OR Apache-2.0 | A development dependency of `langspan-core` and `langspan`, never linked into a release build; the runtime dependencies are unchanged. Default features are off, so no `fork`, `timeout` or `tempfile`. It added `chacha20`, `core_detect`, `rand` 0.10, `rand_core` 0.10, `rand_xorshift` and `unarray` to the lockfile; `bit-set`, `num-traits` and `regex-syntax` were already there. Makes no network request and collects no telemetry; a failing case is written to the crate's `proptest-regressions/` | Generation and shrinking to a minimal failing case are most of a property-test library, and a hand-written one would be as large and less tested. The properties are plain functions of their inputs; another library (`quickcheck`) could drive them with new generators. |
| `stateright` 0.31.0, dev-only | Model checking: every reachable state of the landing push turn, run through the real core's `decide` and `apply`, with safety, liveness and reachability properties and a deterministic counterexample trace ([issue #1385](https://github.com/Langspan/LangSpan.dev/issues/1385), [crates/langspan-models](../crates/langspan-models/README.md)) | MIT | A development dependency of the `langspan-models` crate only, never linked into a release build or into `langspan-core`'s tests; it adds about 0.5 s to a cold `cargo check --workspace --all-targets` and nothing to a check of `langspan-core` or `langspan` alone. It added `ahash`, `ascii`, `choice`, `chunked_transfer`, `crossbeam-utils`, `dashmap`, `getrandom` 0.3, `hashbrown` 0.14, `httpdate`, `id-set`, `nohash-hasher`, `ppv-lite86`, `r-efi`, `rand` 0.9, `rand_chacha`, `rand_core` 0.9, `tiny_http`, `version_check`, `wasip2`, `wit-bindgen`, `zerocopy` and `zerocopy-derive` to the lockfile, all under licenses `deny.toml` already allows. `tiny_http` serves stateright's optional web explorer, which the tests never start; the checks make no network request and collect no telemetry | A breadth-first checker with fingerprinted states, `eventually` properties and path reconstruction is most of a model-checking library; the hand-written search in `crates/langspan-core/tests/interface_hold_model.rs` checks no liveness. The model is plain `init_states`, `actions` and `next_state` functions, so TLA+ (as in `docs/evidence/models/`) or another checker could replace it. |
| `rusqlite` 0.43.0, bundled | Local transactional event log and durable request receipts | MIT | Links SQLite through `libsqlite3-sys`; SQLite is public domain; release footprint not measured yet | Atomic event/outcome commits and recovery need a mature database; the store API is the replacement boundary. |
| `rmcp` 3.11.0 | Official MCP lifecycle, tools and bounded stdio transport | Apache-2.0 | Server/macros/stdio features; client/process transport only for tests; release footprint not measured yet | Avoid maintaining a partial MCP implementation; replace the MCP adapter with a conformant SDK. |
| `signal-hook` 0.3.18 (Unix) | Restore terminal state on external shutdown | MIT OR Apache-2.0 | Already used by Crossterm | Scoped signal handlers let the terminal event loop exit cleanly. |
| `ratatui` 0.30.2 and `crossterm` 0.29.0 | Terminal layout, keyboard events and terminal restoration | MIT | Ratatui with its Crossterm 0.29 backend and default features disabled. Crossterm uses its Unix poll backend (the `use-dev-tty` feature with `filedescriptor`) so a closed terminal cannot trap the input reader in an EOF loop | The interactive CLI owns rendering. The coordinator and web API use their existing data types. |
| `tokio` 1.54.1 | Async stdio, bounded socket service, timeouts and MCP runtime; on Windows, `langspan-windows` uses its `NamedPipeServer` (`net` feature) as the coordinator's pipe ([ADR 0055](adr/0055-windows.md)) | MIT | Explicit runtime, I/O, network, sync, process, signal and timer features (`signal` adds no crate: `signal-hook-registry` was already in the lockfile through `process`); release footprint not measured yet | Provides cancellation and bounded waits; a different runtime can replace the outer adapters. |
| `schemars` 1.2.3 (through `rmcp`, also dev-only in `langspan-core`) | Derives JSON Schema for MCP tool parameters and checks the published WCP discovery schema against the core wire types | MIT | WCP schema generation runs during tests. The SDK also uses the crate at runtime. | Generates field constraints from the same types that read and write protocol frames. |
| `rustix` 1.1.6 | Safe effective-user identity, no-follow file opening flags, deadline-bounded local socket I/O, and the daemon's sleep-inclusive clock | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | Unix process/filesystem/network/poll features for local sockets, bounded hook stdin, directory-relative no-follow Git observation, and process identity; the `time` feature (no added crate, lockfile unchanged) for `clock_gettime` with `CLOCK_BOOTTIME` on Linux and `CLOCK_MONOTONIC` on macOS, which `std::time::Instant` does not offer (`src/time/clock.rs`); the `stdio` feature (no added crate, lockfile unchanged) for a safe `dup2` over standard error, which `langspan live` points at an owner-only log while its screen is up (`src/cli/live.rs`); release footprint not measured yet | Avoid platform constants and unsafe syscall wrappers; replace with equivalent standard-library APIs when available. |
| `windows-sys` 0.61.2, Windows only, through `langspan-windows` | The Win32 calls a native Windows build needs; so far the sleep-inclusive `QueryInterruptTime` clock ([ADR 0055](adr/0055-windows.md), [issue #85](https://github.com/Langspan/LangSpan.dev/issues/85)) | MIT OR Apache-2.0 | Microsoft's raw bindings, with only the `Win32_System_WindowsProgramming` feature; each later slice adds the features its calls need. It was already in the lockfile through `tokio` and others, so the lockfile adds only the `langspan-windows` crate. Linked only on Windows; release footprint not measured yet | Every call is `unsafe`, so it is confined to `langspan-windows`, whose safe API is the replacement boundary; a maintained safe wrapper could replace it there. |
| `tree-sitter` 0.27.2 | Incremental parser runtime used by `langspan-graph` to read the structure of source files | MIT | C runtime compiled at build time through `cc`; release footprint not measured yet | Writing parsers for each indexed language by hand is not credible; the crate boundary (`extract`, `diff`) is the replacement point for any other parser. |
| `tree-sitter-rust` 0.24.2, `tree-sitter-python` 0.25.0, `tree-sitter-typescript` 0.23.2, `tree-sitter-go` 0.25.0 | Grammars for the indexed languages | MIT | Generated C parsers, several megabytes of source each, compiled in; release footprint not measured yet | The official grammars for each language; each can be removed with its `Language` variant. |
| `tree-sitter-java` 0.23.5 | Grammar for Java files (`.java`), added for roadmap D6 ([issue #55](https://github.com/Langspan/LangSpan.dev/issues/55)) | MIT | A generated C parser compiled in through `cc`; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled release archive is 430,136 bytes (macOS arm64, pinned toolchain, 25 November 2026; one build), beside 230,184 for Go and 1,139,536 for Rust on the same build. Makes no network request and collects no telemetry | The official grammar from the Tree-sitter organization. A hand-written Java parser would have to track generics, annotations, records and modules, and nothing else here would share it. Remove it with `Language::Java` and its match arms in `crates/langspan-graph`; Java files then return to the blind-spots list. |
| `tree-sitter-c-sharp` 0.24.0 | Grammar for C# files (`.cs`), added for roadmap D6 ([issue #55](https://github.com/Langspan/LangSpan.dev/issues/55)) | MIT | A generated C parser compiled in through `cc`; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled release archive is 7,280,280 bytes (macOS arm64, pinned toolchain, 26 November 2026; one build), the largest grammar here, beside 430,136 for Java and 2,903,736 for TypeScript on the same build; the growth of the linked binary is not measured. Makes no network request and collects no telemetry | The official grammar from the Tree-sitter organization. A hand-written C# parser would have to track generics, attributes, properties, records, nullable types and preprocessor lines, and nothing else here would share it. Remove it with `Language::CSharp`, `crates/langspan-graph/src/csharp.rs` and its match arms; C# files then return to the blind-spots list. |
| `tree-sitter-c` 0.24.2 | Grammar for C files and headers (`.c`, `.h`), added for roadmap D6 ([issue #55](https://github.com/Langspan/LangSpan.dev/issues/55)) | MIT | A generated C parser compiled in through `cc`; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled release archive is 645,608 bytes (macOS arm64, pinned toolchain, 28 November 2026; one build), beside 430,136 for Java and 230,184 for Go on the same build; the growth of the linked binary is not measured. Makes no network request and collects no telemetry | The official grammar from the Tree-sitter organization. A hand-written C parser would have to track declarators, function pointers, typedef names and preprocessor lines, and nothing else here would share it. Remove it with `Language::C`, `Language::CHeader`, `crates/langspan-graph/src/c.rs` and its match arms; C files and headers then return to the blind-spots list. |
| `tree-sitter-cpp` 0.23.4 | Grammar for C++ files and headers (`.cpp`, `.cc`, `.cxx`, `.c++`, `.hpp`, `.hh`, `.hxx`, `.h++`), added for roadmap D6 ([issue #782](https://github.com/Langspan/LangSpan.dev/issues/782)) | MIT | A generated C parser compiled in through `cc`, plus a hand-written C scanner for raw string literals; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled debug archive is 3,569,208 bytes (macOS arm64, pinned toolchain, 29 November 2026; one build); the release archive and the growth of the linked binary are not measured. Makes no network request and collects no telemetry | The official grammar from the Tree-sitter organization. A hand-written C++ parser would have to track templates, qualified names, declarators and access labels, and nothing else here would share it. Remove it with `Language::Cpp`, `Language::CppHeader` and their match arms (the C++ rules in `crates/langspan-graph/src/c.rs` are then unused); C++ files then return to the blind-spots list. |
| `tree-sitter-kotlin-ng` 1.1.0 | Grammar for Kotlin files and scripts (`.kt`, `.kts`), added for roadmap D6 ([issue #783](https://github.com/Langspan/LangSpan.dev/issues/783)) | MIT | A generated C parser compiled in through `cc`, plus a hand-written C scanner for implicit semicolons, multiline strings and block comments; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled debug archive is 3,582,000 bytes (macOS arm64, pinned toolchain, 29 November 2026; one build), beside 3,569,208 for C++ on the same build; the release archive and the growth of the linked binary are not measured. Makes no network request and collects no telemetry | The grammar maintained by the tree-sitter-grammars organization. A hand-written Kotlin parser would have to track optional semicolons, trailing lambdas, string templates and modifiers, and nothing else here would share it. Remove it with `Language::Kotlin`, `crates/langspan-graph/src/kotlin.rs` and its match arms; Kotlin files then return to the blind-spots list. |
| `tree-sitter-swift` 0.7.4 | Grammar for Swift files (`.swift`), added for roadmap D6 ([issue #784](https://github.com/Langspan/LangSpan.dev/issues/784)) | MIT | A generated C parser (`parser.c`, shipped in the crate, so the build runs no generator) compiled in through `cc`, plus a hand-written C scanner for operators, comments and string delimiters; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled debug archive is 4,478,248 bytes (macOS arm64, pinned toolchain, 29 November 2026; one build), beside 3,582,000 for Kotlin on the same build; the release archive and the growth of the linked binary are not measured. Makes no network request and collects no telemetry | The most used Swift grammar for Tree-sitter, maintained by its author. A hand-written Swift parser would have to track optional semicolons, trailing closures, argument labels, attributes and string interpolation, and nothing else here would share it. Remove it with `Language::Swift`, `crates/langspan-graph/src/swift.rs` and its match arms; Swift files then return to the blind-spots list. |
| `tree-sitter-ruby` 0.23.1 | Grammar for Ruby files (`.rb`), added for roadmap D6 ([issue #55](https://github.com/Langspan/LangSpan.dev/issues/55)) | MIT | A generated C parser compiled in through `cc`, plus a hand-written C scanner for heredocs and string literals; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled size is not measured yet. Makes no network request and collects no telemetry | The official grammar from the Tree-sitter organization. A hand-written Ruby parser would have to track heredocs, blocks, optional parentheses and string interpolation, and nothing else here would share it. Remove it with `Language::Ruby`, `crates/langspan-graph/src/ruby.rs` and its match arms; Ruby files then return to the blind-spots list. |
| `tree-sitter-php` 0.25.2 | Grammar for PHP files (`.php`), added for roadmap D6 ([issue #55](https://github.com/Langspan/LangSpan.dev/issues/55)); it parses PHP with its HTML around it | MIT | A generated C parser compiled in through `cc`, plus a hand-written C scanner for heredocs and the text outside `<?php` tags; it depends only on `tree-sitter-language` and `cc`, both already in the lockfile, so no new transitive crate. Its compiled size is not measured yet. Makes no network request and collects no telemetry | The official grammar from the Tree-sitter organization. A hand-written PHP parser would have to track heredocs and nowdocs, string interpolation, attributes and the switch between HTML and code, and nothing else here would share it. Remove it with `Language::Php`, `crates/langspan-graph/src/php.rs` and its match arms; PHP files then return to the blind-spots list. |
| `typescript` 5.9.3 and `@types/node` 22.19.19 (with its `undici-types` 6.21.0), CI-only | Type-checks the TypeScript client in `clients/typescript`, and compiles the JavaScript and type declarations that `npm pack` puts in its tarball ([issue #632](https://github.com/Langspan/LangSpan.dev/issues/632)) | Apache-2.0 (`typescript`), MIT (`@types/node`, `undici-types`) | Installed by the `TypeScript client` workflow alone, with `npm ci` from the committed `clients/typescript/package-lock.json` (each tarball checked against its integrity hash) and install scripts off; the tarball holds the compiler's output and none of these packages, and the client has no runtime dependency. Node runs the client's `.ts` files by stripping their types | A type checker can't reasonably be hand-written. Without it the types are unchecked documentation; another checker that reads `tsconfig.json` could replace it. |
| `sha2` 0.11.1 | Hook retry identities, observed contents and the event chain | MIT OR Apache-2.0 | No additional features; the released MCP server already links the same version through `rmcp` | RustCrypto's maintained SHA-2; FIPS 180-4 examples and independently computed retry IDs pin the byte format, so any SHA-256 implementation could replace it. |
| `libfuzzer-sys` 0.4.12, fuzz targets only | Runs the fuzz targets in `fuzz/` | (MIT OR Apache-2.0) AND NCSA | A separate package with its own `fuzz/Cargo.lock`; nothing reaches the main lockfile or any build of LangSpan | A coverage-guided fuzzer can't credibly be hand-written; the targets are plain functions of a byte slice, so another engine could run them. |
| `regex` =1.13.2 (`std`, `unicode`, `perf` only), `sha2` =0.11.1 (no default features), `serde_json` =1.0.157 (`std` only), `libc` =0.2.191 (no default features), `roxmltree` =0.21.3 (`std` only), `tree-sitter` =0.27.2 and `tree-sitter-rust` =0.24.2, landing-gate tool only | The `tools/gate-checks` package: Tier 1, the landing gate's ratchet, content, docs and CI checks, and the hosted CI and GitHub checks (`ci-shards`, `flaky-tests`, `slow-tests`, `ci-main-red`, `cla`, `issue-close`, `test-integrity`) as one binary that `scripts/gate-checks.sh` builds and caches ([issue #1398](https://github.com/Langspan/LangSpan.dev/issues/1398)) | MIT OR Apache-2.0 (`tree-sitter`, `tree-sitter-rust`: MIT) | A separate package, excluded from the workspace, with its own `tools/gate-checks/Cargo.lock`; every crate in that lockfile except `roxmltree` is already in the main lockfile at the same version, and `roxmltree` has no dependency outside it. Nothing reaches any build of LangSpan. Tier 1, `ci-main-red`, `cla` and `issue-close` call GitHub through `gh`; the tool itself makes no network request and collects no telemetry | Matching the Python checks' regular expressions needs a regex engine (lookarounds the Python uses are emulated by hand); the content check's salted digests need SHA-256; the docs tables, `gh`'s output and coverage exports are JSON; Tier 1 stops its whole process group at its deadline, which needs `setpgid` and `killpg`; nextest's JUnit reports are XML; the test-integrity diff parses Rust with the same grammar `langspan-graph` links. The Python checks it replaced are deleted; its golden tests (`tools/gate-checks/tests/golden.rs`) and unit tests pin the outputs they gave. |

Hook retry identities, observed contents and the event chain use RustCrypto’s `sha2` 0.11.1 (MIT OR Apache-2.0). The released MCP server already links the same version through `rmcp`. The direct dependency enables no additional features. FIPS 180-4 examples and independently computed retry IDs check the persisted byte format.

The observer also uses a hand-written SHA-1 (`src/git/sha1.rs`, about 70 lines) for one purpose: computing the Git blob ID of a working file in a SHA-1 repository, to tell whether it equals the indexed blob without starting a Git process per file. It is not used for authentication, secrecy or integrity against an adversary. It's pinned to FIPS 180-4 test vectors and to a blob ID checked against `git hash-object`. It can be replaced by any SHA-1 crate without changing behavior.

The dashboard (ADR 0013) adds no dependency. Its HTTP server is the standard
library's `TcpListener` serving two fixed `GET` routes with bounded request
heads, which needs neither an HTTP crate nor an async framework; its access
token reads `/dev/urandom` (`BCryptGenRandom` on Windows) instead of a
random-number crate; and a 15-line
Base64 encoder, pinned to the RFC 4648 test vectors, writes the SHA-256 hashes
in its content security policy. A hosted or multi-route server would be the
point to adopt a maintained HTTP crate.

None of the application uses above performs an outbound network request or
collects telemetry. Cargo downloads and dependency-advisory checks are build-time
network operations. A release-size measurement is still needed; research hook
sizes are not measurements of this application.

## Build and verification tools

`cargo-deny` 0.22.1 (MIT OR Apache-2.0) checks the locked dependency graph for
the four release targets against `deny.toml`: RustSec advisories (it replaced
`cargo-audit` 0.23.0 here), the license allow-list, banned or wildcard
requirements, and that every crate comes from crates.io. The allow-list is
exactly what the tree uses today, found with `cargo deny check licenses`:
Apache-2.0, MIT, Unicode-3.0 (`unicode-ident`) and Zlib (`foldhash`). It is
installed separately and is not linked into LangSpan. Fetching the advisory
database is its one network access, an explicit verification step; another
RustSec-compatible checker could replace it.

`cargo-machete` 0.10.1 (MIT) reports dependencies a manifest names but no
source file uses; it reads the sources only and makes no network request.
`zizmor` 1.33.1 (MIT) audits `.github/` for workflow security problems; CI
installs it from PyPI with `pipx`, and its online audits query the GitHub API
with the job's read-only token.

The parse engine of `gate-checks test-integrity diff` links two crates,
`tree-sitter` 0.27.2 (MIT, the parser runtime) and `tree-sitter-rust` 0.24.2
(MIT, the same Rust grammar version `langspan-graph` links), pinned in
`tools/gate-checks/Cargo.toml` and `Cargo.lock` and built with the rest of
`gate-checks`; they are part of `gate-checks` only, not of the `langspan`
binary. There is no venv, setup step or download: once `gate-checks` is built
the parser is always available, it makes no network request and collects no
telemetry, and there is no fallback engine. Matching changed diff lines is
what the retired text engine's false positives came from; another Rust parser
could replace tree-sitter behind the model in
`tools/gate-checks/src/hosted/test_integrity/model.rs`.

The fuzz targets in `fuzz/` (`.github/workflows/fuzz.yml`,
[issue #338](https://github.com/Langspan/LangSpan.dev/issues/338)) are a
separate package with its own workspace and `fuzz/Cargo.lock`, so they add
nothing to the main lockfile, `cargo deny` or any build of LangSpan.
`cargo-fuzz` 0.13.1 (MIT OR Apache-2.0) builds and runs them on a pinned
nightly compiler. They link `libfuzzer-sys` 0.4.12 ((MIT OR Apache-2.0) AND
NCSA), which compiles LLVM's libFuzzer through `cc` and brings `arbitrary`
1.5.0 and `jobserver` 0.1.35 (both MIT OR Apache-2.0); every other crate is at
the main lockfile's version. Writing a coverage-guided fuzzer by hand is not
credible; the targets are plain functions of a byte slice, so another engine
(AFL++ through `afl.rs`) could drive them. None of these makes a network
request at run time or collects telemetry.

GitHub Actions pins every action by full commit SHA, each resolved from the
action's official release tag: `actions/checkout` v7.0.1
(`3d3c42e5aac5ba805825da76410c181273ba90b1`, MIT) and `Swatinem/rust-cache`
v2.9.3 (`d1527c8f67ef9af357290475d4af4b0fab8f12e0`, LGPL-3.0, a build-time
tool only). The check workflow has no token permission by default and grants
each job only repository read access; it does not persist Git credentials, and
only runs on `main` save the cache.

The release workflow (`.github/workflows/release.yml`) runs only in the
public repository and adds build-time tools, none linked into LangSpan:
`cargo-about` 0.9.3 (MIT OR Apache-2.0) writes `THIRD-PARTY-LICENSES.html`
from `packaging/about.toml`, with the same license allow-list as `deny.toml`;
`cargo-cyclonedx` 0.5.10 (Apache-2.0) writes a CycloneDX 1.5 SBOM per target.
Its actions, pinned the same way: `googleapis/release-please-action` v5.0.0
(`45996ed1f6d02564a971a2fa1b5860e934307cf7`, Apache-2.0),
`actions/upload-artifact` v7.0.2 (`cf430e030ddbb5b0abf93d22962f4752f3646cd9`,
MIT), `actions/download-artifact` v8.0.2
(`9000827ccba6bdab643e8b6fd33ac0654aef8333`, MIT),
`actions/attest-build-provenance` v4.2.2
(`4d101475d8b20a2381f78447822ac1eab6504dd8`, MIT) and `actions/attest` v4.2.2
(`1e69f48acb82d1966a394da916b4c1698aa569d6`, MIT). The Scorecard workflow adds
`ossf/scorecard-action` v2.6.0 (`23f22cd43608bae7a1f1fa2603d7314dee9538a5`,
Apache-2.0) and `github/codeql-action/upload-sarif` v4.39.5
(`915412ff23e8b7659517e607487dbeae018f2934`, MIT).

## Initial audit finding

The 24 November 2026 `cargo audit` run reported no vulnerability findings and one
maintenance warning (`cargo deny` reports the same advisory): [`RUSTSEC-2026-0543`](https://rustsec.org/advisories/RUSTSEC-2026-0543/),
`chrono` 0.4.45 is unmaintained and has no fixed upgrade. `cargo tree -i chrono
--edges normal` identifies `rmcp` and its `schemars` dependency as the introducing
packages. `deny.toml` fails on unmaintained crates anywhere in the tree and lists this one
advisory as its only ignore, with this reason, so it stays a recorded decision
rather than a silent warning; any other unmaintained crate fails CI. Follow the
upstream SDK/schema migration; the local coordination core uses injected monotonic
time and does not depend on chrono. The audit is not a zero-warning result.

M3 adds no Rust package or Cargo feature dependency. Its observer invokes the locally installed Git binary for bounded read-only operations; its process-incarnation probe is Linux-specific. The M5 orchestration harness uses Python's standard library and is a development tool, not a runtime dependency.
