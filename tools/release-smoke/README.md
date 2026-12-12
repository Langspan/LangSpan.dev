# release-smoke

`release-smoke` tests the artifact LangSpan ships, not the tree `cargo test` builds (issue #1409, Part A). It has five commands:

- `release-smoke packaged` installs a candidate the way the npm package does and runs it end to end.
- `release-smoke upgrade` runs a candidate on a store an earlier release wrote.
- `release-smoke perf` times the candidate against the ceilings in `perf-ceilings.tsv`.
- `release-smoke summary` prints the compact verification block for a pre-release.
- `release-smoke golden` writes a new golden store from a released binary.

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
- runs `langspan demo`: two sessions edit one file, the second is refused while the first holds it and admitted once the hold ends;
- stops the coordinator.

The test fails if any of these happens:

- the npm tarball or the release archive lacks a packaged file, or holds one outside its allowlist (`NPM_REQUIRED`, `ARCHIVE_REQUIRED`), such as a source map;
- the two sessions in `langspan demo` are not refused and then admitted;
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

## The upgrade smoke test

```sh
release-smoke upgrade --binary target/release/langspan --report upgrade.tsv
```

It restores the golden store in `fixtures/golden-0.56.0`, which LangSpan 0.56.0 wrote. Its README says how it was made. In a fresh `HOME`, the test then:

- runs `events verify` on the restored store;
- runs `replay`, which must show the store's note, message and intent;
- starts the candidate's coordinator on the store, which migrates it if its schema is older;
- moves workspace `app` to a checkout of its own and waits for its scan. It reads the event log 1000 events at a time from where it left off, and pauses 25 ms when a read reaches the end of the log;
- runs `doctor`, which must find no problem;
- runs `replay` again.

`--fixture DIR` uses another golden store.

With `--from-npm-latest`, the test installs the published `langspan@latest` from npm into the new `HOME`. It records the same kinds of state with that release, then runs the candidate on that store. This mode needs the npm registry and GitHub. When `npm view langspan@latest` cannot reach the registry, the test reports `skip` with the reason and exits 0. That covers a failed name lookup, a refused, reset or timed-out connection, and an unreachable network. Any other `npm view` error fails the step `npm-latest` with npm's message, such as `E404` when the registry has no `langspan` or `E401` when it requires authentication. `--npm-registry URL` points it at a mirror.

## Perf ratchets

```sh
cargo build --release --locked --manifest-path tools/gate-checks/Cargo.toml
release-smoke perf --binary target/release/langspan \
  --gate-checks tools/gate-checks/target/release/gate-checks --out perf.tsv
```

The binary paths depend on your Cargo target directory. Each metric is the median of `--runs` runs (default 5):

- `startup` is `langspan --version` from a fresh copy of the binary, with no coordinator. The first run is reported on stderr and not counted, because it includes the operating system's first-run checks.
- `gate-checks` is `gate-checks ratchets --check .` on a fixed repository that the command writes: 64 Rust modules and 16 tests. Without `--gate-checks`, it is not measured.
- `replay` is `langspan replay` on the golden store.

`perf-ceilings.tsv` holds one line per metric: the metric, its ceiling in milliseconds or `-`, and `enforced` or `record-only`. A run fails only when an `enforced` metric's median is over its ceiling. Since #1409 every metric is `enforced`: `startup` 20 ms, `gate-checks` 300 ms and `replay` 15 ms.

Each ceiling is about 3 times the slowest runner's median. On the three `@next` cuts of 11 Dec (runs 48787236416, 48792214323 and 48885007378), the medians of 9 runs were `startup` 1 ms, `gate-checks` 27 ms and `replay` 1 to 2 ms on Linux, and `startup` 2 to 5 ms, `gate-checks` 53 to 93 ms and `replay` 3 to 4 ms on macOS. The `startup` and `replay` ceilings keep a floor above 3 times, since a 1 ms step is a large share of a 5 ms median. To change a ceiling, measure again on the same runners and keep that headroom. `perf` does not run on Windows yet: the bounded process runner it shares with the other commands is Unix-only, so it needs a Windows port first.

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
- the golden store passes `upgrade`;
- a store with one field changed in place fails at `events-verify`;
- a store whose schema version says 99 fails when the coordinator opens it;
- a `startup` ceiling of 0 ms fails `perf`, and the committed enforced ceilings pass;
- `--from-npm-latest` skips, with its reason, when the registry is unreachable;
- `--from-npm-latest` fails with npm's `E404` or `E401` when a local test registry answers 404 or 401.

The fast checks include the golden archive's tar headers: every owner and group field must be numeric or empty, and no header field may equal the current `$USER`. An archive packed with the host's names fails the same check.

## The report format

`--report FILE` writes one line per step, with five tab-separated fields: suite, step, `pass`, `fail` or `skip`, milliseconds, and detail. The last line of a suite is its `total` step.

## The verification summary

```sh
release-smoke summary --target-sha "$SHA" --previous-sha "$LAST_NEXT_SHA" \
  --checksums dist/SHA256SUMS --smoke packaged.tsv --smoke upgrade.tsv \
  --smoke upgrade-npm-latest.tsv --perf perf.tsv \
  --stateright unchanged --flake-rate "0.4% (2 of 500)" --reverts 1
```

It prints a Markdown block for the pre-release body. It covers the target and commit range, the artifact checksums, each smoke suite with its duration, each perf metric against its ceiling, the stateright state-chart diff, the `ledger-nightly` flake rate and the `trunk` revert count. Each input is optional, and a missing one reads "unavailable". `--smoke` may be given more than once.

A perf file, as `perf --out` writes it, has one line per metric, with four tab-separated fields:

- the metric;
- the measured milliseconds;
- the ceiling in milliseconds, or `-`;
- `enforced` or `record-only`.

## In CI (Part B)

The `@next` workflow is a separate `hosted_policy` change. On each of Linux and macOS it can run:

```sh
cargo build --release --locked --bin langspan
cargo build --release --locked --manifest-path tools/gate-checks/Cargo.toml
cargo build --release --locked --manifest-path tools/release-smoke/Cargo.toml
SMOKE=tools/release-smoke/target/release/release-smoke
$SMOKE packaged --binary target/release/langspan --report "$RUNNER_TEMP/packaged.tsv"
$SMOKE upgrade --binary target/release/langspan --report "$RUNNER_TEMP/upgrade.tsv"
$SMOKE upgrade --binary target/release/langspan --from-npm-latest --report "$RUNNER_TEMP/upgrade-npm-latest.tsv"
$SMOKE perf --binary target/release/langspan \
  --gate-checks tools/gate-checks/target/release/gate-checks --runs 9 --out "$RUNNER_TEMP/perf.tsv"
```

It then passes the reports to `summary` in the publish job.
