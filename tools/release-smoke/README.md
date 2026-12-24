# release-smoke

`release-smoke` tests the artifact LangSpan ships, not the tree `cargo test` builds (issue #1409, Part A). It has two commands:

- `release-smoke packaged` installs a candidate the way the npm package does and runs it end to end.
- `release-smoke perf` times the candidate against the ceilings in `perf-ceilings.tsv`.

This crate is its own Cargo workspace, so a plain `cargo test` at the repository root never builds it. Every command runs on macOS and Linux.

## The packaged smoke test

```sh
cargo build --release --locked --bin langspan
cargo run --locked --manifest-path tools/release-smoke/Cargo.toml -- \
  packaged --binary target/release/langspan --report packaged.tsv
```

It needs `node` (18 or later), `npm`, `git` and `tar` on `PATH`, and it makes no network request.

The test uses the packaging path the release uses:

1. It packs the binary as a release archive (`langspan-vX.Y.Z-TARGET.tar.gz`), writes its `SHA256SUMS` and stages the npm package with `packaging/npm/stage.js`.
2. It packs the staged package with `npm pack` and checks that the tarball holds exactly the files in `NPM_REQUIRED` (`src/contents.rs`): none missing, none extra.
3. It installs the tarball with `npm install --global --ignore-scripts` into a fresh `HOME` under `/tmp`.
4. It runs the package's own `install.js`, which downloads the archive, checks it against `SHA256SUMS` and unpacks the binary. The archive comes from a loopback server instead of GitHub; nothing else changes.

Every command runs with an empty environment apart from `HOME`, `PATH`, `TMPDIR` and a few Git and npm settings. From the installed `langspan` command, the test then:

- runs `--version`;
- starts the coordinator in its default state directory under the new `HOME`;
- runs `doctor`, which must find no problem;
- creates a Git repository with `.langspan/land.json`, a gate script and a local bare remote, and registers it as a workspace;
- lands a commit onto the bare remote through the gate;
- runs `replay`;
- sends the hook calls of two sessions that edit one file, to a coordinator of their own: the second is refused with the conflict notice while the first holds the file and admitted afterwards, and nothing is left behind;
- stops the coordinator.

The test fails if any of these happens:

- the npm tarball or the release archive lacks a packaged file, or holds one outside its allowlist (`NPM_REQUIRED`, `ARCHIVE_REQUIRED`), such as a source map;
- the second session is not refused and then admitted, or its coordinator or files stay behind;
- the release archive packs `langspan` without every execute bit, which `install.sh` and Homebrew would install as packed;
- an installed file is not executable;
- the installed command or binary resolves outside the new `HOME`;
- `doctor` or `replay` prints a path outside the scratch directory;
- any command, or the coordinator's log, prints the host's own home directory. A `PATH` entry the test passed in, such as an nvm copy of `node`, does not count.

A failed run keeps its scratch directory and prints its path.

For a release's own archives, as the release workflow builds them, give the directory that holds `SHA256SUMS` and the archives. Add `--npm-tarball` to test a tarball that was already packed from that `SHA256SUMS`:

```sh
release-smoke packaged --release-dir dist --npm-tarball langspan-0.57.0.tgz --report packaged.tsv
```

With `--release-dir`, the release archive must also hold `LICENSE`, `NOTICE`, `README.md`, `CHANGELOG.md` and `THIRD-PARTY-LICENSES.html`. With `--binary`, the test builds the archive itself, so it does not check the notices file.

## Perf ratchets

```sh
cargo build --release --locked --manifest-path tools/gate-checks/Cargo.toml
release-smoke perf --binary target/release/langspan \
  --gate-checks tools/gate-checks/target/release/gate-checks --out perf.tsv
```

The binary paths depend on your Cargo target directory. Each metric is the median of `--runs` runs (default 5):

- `startup` is `langspan --version` from a fresh copy of the binary, with no coordinator. The first run is reported on stderr and not counted, because it includes the operating system's first-run checks.
- `gate-checks` is `gate-checks ratchets --check .` on a fixed repository that the command writes: 64 Rust modules and 16 tests. Without `--gate-checks`, it is not measured.
- `replay` is `langspan replay` on a store the candidate wrote: a workspace, a session, an intent, a note and a message.

`perf-ceilings.tsv` holds one line per metric: the metric, its ceiling in milliseconds or `-`, and `enforced` or `record-only`. A run fails only when an `enforced` metric's median is over its ceiling. Since #1409 every metric is `enforced`: `startup` 20 ms, `gate-checks` 300 ms and `replay` 15 ms.

Each ceiling is about 3 times the slowest runner's median. On three pre-releases of 11 Dec (runs 48787236416, 48792214323 and 48885007378), the medians of 9 runs were `startup` 1 ms, `gate-checks` 27 ms and `replay` 1 to 2 ms on Linux, and `startup` 2 to 5 ms, `gate-checks` 53 to 93 ms and `replay` 3 to 4 ms on macOS. The `startup` and `replay` ceilings keep a floor above 3 times, since a 1 ms step is a large share of a 5 ms median. To change a ceiling, measure again on the same runners and keep that headroom. `perf` does not run on Windows yet: the bounded process runner it shares with the other commands is Unix-only, so it needs a Windows port first.

One local data point, not a baseline: on an Apple Silicon Mac that was building other lanes at the time, on 10 December 2026, the medians of 9 runs were `startup` 4 ms, `gate-checks` 34 ms and `replay` 2 ms. The first `startup` run took about 780 ms.

## Tests

```sh
cargo test --locked --manifest-path tools/release-smoke/Cargo.toml
LANGSPAN_SMOKE_BINARY=target/release/langspan \
  cargo test --locked --manifest-path tools/release-smoke/Cargo.toml -- --ignored
```

The first command runs the fast checks. The second runs the end-to-end cases:

- an intact candidate installs and runs;
- a tarball without `package/install.js` fails at `tarball-contents`;
- an archive without `NOTICE` fails before anything is installed;
- an archive whose `langspan` is packed 0644 fails before anything is installed;
- a `startup` ceiling of 0 ms fails `perf`, and the committed enforced ceilings pass.

## The report format

`--report FILE` writes one line per step, with five tab-separated fields: suite, step, `pass`, `fail` or `skip`, milliseconds, and detail. The last line of a suite is its `total` step.

A perf file, as `perf --out` writes it, has one line per metric, with four tab-separated fields:

- the metric;
- the measured milliseconds;
- the ceiling in milliseconds, or `-`;
- `enforced` or `record-only`.

## In CI

`release.yml` runs `packaged`, both `upgrade` forms and `perf --runs 9` on each release's own archives, on Linux and macOS, before it publishes the release. `check.yml` runs the end-to-end tests on `main`, each night and on a manual run.
