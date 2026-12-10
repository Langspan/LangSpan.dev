# release-smoke

`release-smoke` tests the artifact LangSpan ships, not the tree `cargo test` builds (issue #1409, Part A). It has two commands:

- `release-smoke packaged` installs a candidate the way the npm package does and runs it end to end.
- `release-smoke summary` prints the compact verification block for a pre-release.

This crate is its own Cargo workspace, so a plain `cargo test` at the repository root never builds it.

## The packaged smoke test

```sh
cargo build --release --locked --bin langspan
cargo run --locked --manifest-path tools/release-smoke/Cargo.toml -- \
  packaged --binary target/release/langspan --report packaged.tsv
```

It needs `node` (18 or later), `npm`, `git` and `tar` on `PATH`, and it makes no network request.

The test uses the packaging path the release uses:

1. It packs the binary as a release archive (`langspan-vX.Y.Z-TARGET.tar.gz`), writes its `SHA256SUMS` and stages the npm package with `packaging/npm/stage.js`.
2. It packs the staged package with `npm pack` and checks that the tarball holds every file the package needs.
3. It installs the tarball with `npm install --global --ignore-scripts` into a fresh `HOME` under `/tmp`.
4. It runs the package's own `install.js`, which downloads the archive, checks it against `SHA256SUMS` and unpacks the binary. The archive comes from a loopback server instead of GitHub; nothing else changes.

Every command runs with an empty environment apart from `HOME`, `PATH`, `TMPDIR` and a few Git and npm settings. From the installed `langspan` command, the test then:

- runs `--version`;
- starts the coordinator in its default state directory under the new `HOME`;
- runs `doctor`, which must find no problem;
- creates a Git repository with `.langspan/land.json`, a gate script and a local bare remote, and registers it as a workspace;
- lands a commit onto the bare remote through the gate;
- runs `replay`;
- stops the coordinator.

The test fails if any of these happens:

- the npm tarball or the release archive lacks a packaged file;
- the release archive packs `langspan` without every execute bit, which `install.sh` and Homebrew would install as packed;
- an installed file is not executable;
- the installed command or binary resolves outside the new `HOME`;
- `doctor` or `replay` prints a path outside the scratch directory;
- any command prints the host's own home directory.

A failed run keeps its scratch directory and prints its path.

For a release's own archives, as the release workflow builds them, give the directory that holds `SHA256SUMS` and the archives. Add `--npm-tarball` to test a tarball that was already packed from that `SHA256SUMS`:

```sh
release-smoke packaged --release-dir dist --npm-tarball langspan-0.57.0.tgz --report packaged.tsv
```

With `--release-dir`, the release archive must also hold `LICENSE`, `NOTICE`, `README.md`, `CHANGELOG.md` and `THIRD-PARTY-LICENSES.html`. With `--binary`, the test builds the archive itself, so it does not check the notices file.

The npm package installs only on macOS and Linux, so this test runs only there.

### Tests

```sh
cargo test --locked --manifest-path tools/release-smoke/Cargo.toml
LANGSPAN_SMOKE_BINARY=target/release/langspan \
  cargo test --locked --manifest-path tools/release-smoke/Cargo.toml --test packaged -- --ignored
```

The first command runs the fast checks. The second runs the end-to-end cases:

- an intact candidate passes;
- a tarball without `package/install.js` fails at `tarball-contents`;
- an archive without `NOTICE` fails before anything is installed.

## The report format

`--report FILE` writes one line per step, with five tab-separated fields: suite, step, `pass`, `fail` or `skip`, milliseconds, and detail. The last line of a suite is its `total` step.

## The verification summary

```sh
release-smoke summary --target-sha "$SHA" --previous-sha "$LAST_NEXT_SHA" \
  --checksums dist/SHA256SUMS --smoke packaged.tsv --perf perf.tsv \
  --stateright unchanged --flake-rate "0.4% (2 of 500)" --reverts 1
```

It prints a Markdown block for the pre-release body. It covers the target and commit range, the artifact checksums, each smoke suite with its duration, each perf metric against its ceiling, the stateright state-chart diff, the `ledger-nightly` flake rate and the `trunk` revert count. Each input is optional, and a missing one reads "unavailable". `--smoke` may be given more than once.

A perf file has one line per metric, with four tab-separated fields:

- the metric;
- the measured milliseconds;
- the ceiling in milliseconds, or `-`;
- `enforced` or `record-only`.

## In CI (Part B)

The `@next` workflow is a separate `hosted_policy` change. On each of Linux and macOS it can run:

```sh
cargo build --release --locked --bin langspan
cargo run --locked --manifest-path tools/release-smoke/Cargo.toml -- \
  packaged --binary target/release/langspan --report "$RUNNER_TEMP/packaged.tsv"
```

It then passes the reports to `summary` in the publish job.
