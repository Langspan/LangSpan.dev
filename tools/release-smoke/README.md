# release-smoke

`release-smoke` tests the artifact LangSpan ships, not the tree `cargo test` builds (issue #1409, Part A). It has three commands:

- `release-smoke packaged` installs a candidate the way the npm package does and runs it end to end.
- `release-smoke upgrade` runs a candidate on a store an earlier release wrote.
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

- runs `--version`, and times it before a coordinator runs;
- starts the coordinator in its default state directory under the new `HOME`;
- runs `doctor`, which must find no problem;
- creates a Git repository with `.langspan/land.json`, a gate script and a local bare remote, and registers it as a workspace;
- lands a commit onto the bare remote through the gate;
- runs `replay`, and times it;
- sends the hook calls of two sessions that edit one file, to a coordinator of their own: the second is refused with the conflict notice while the first holds the file and admitted afterwards, and nothing is left behind;
- stops the coordinator.

The test fails if any of these happens:

- the npm tarball or the release archive lacks a packaged file, or holds one outside its allowlist (`NPM_REQUIRED`, `ARCHIVE_REQUIRED`), such as a source map;
- the median of 9 runs is over its limit: 20 ms for `--version`, 15 ms for `replay`;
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

## The upgrade smoke test

```sh
release-smoke upgrade --binary target/release/langspan --report upgrade.tsv
```

It restores the golden store in `fixtures/golden-0.70.0`, which LangSpan 0.70.0 wrote. Its README says how it was made. In a fresh `HOME`, the test then:

- runs `events verify` on the restored store;
- runs `replay`, which must show the store's note, message and intent;
- starts the candidate's coordinator on the store, which migrates it if its schema is older;
- moves workspace `app` to a checkout of its own and waits for its scan. It reads the event log 1000 events at a time from where it left off, and pauses 25 ms when a read reaches the end of the log;
- runs `doctor`, which must find no problem;
- runs `replay` again.

`--fixture DIR` uses another golden store.

With `--from-npm-latest`, the test installs the published `langspan@latest` from npm into the new `HOME`. It records the same kinds of state with that release, then runs the candidate on that store. This mode needs the npm registry and GitHub. When `npm view langspan@latest` cannot reach the registry, the test reports `skip` with the reason and exits 0. That covers a failed name lookup, a refused, reset or timed-out connection, and an unreachable network. Any other `npm view` error fails the step `npm-latest` with npm's message, such as `E404` when the registry has no `langspan` or `E401` when it requires authentication. `--npm-registry URL` points it at a mirror.

## The time limits

`startup-time` and `replay-time` run the installed binary itself, without the npm wrapper. The first run is not counted, because it includes the operating system's first-run checks. The limits are `STARTUP_LIMIT` and `REPLAY_LIMIT` in `src/packaged.rs`, a little over 3 times the slowest runner's median. On three pre-releases of 11 Dec (runs 48787236416, 48792214323 and 48885007378), the medians were 1 ms for both on Linux, at most 5 ms for `--version` and 4 ms for `replay` on macOS. To change a limit, measure on the release's runners and keep that headroom.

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
- a candidate over a time limit fails at `startup-time` or `replay-time`, judged by a given time and not by the machine's load;
- `--from-npm-latest` skips, with its reason, when the registry is unreachable;
- `--from-npm-latest` fails with npm's `E404` or `E401` when a local test registry answers 404 or 401.

The fast checks include the golden archive's tar headers: every owner and group field must be numeric or empty, and no header field may equal the current `$USER`. An archive packed with the host's names fails the same check.

## The report format

`--report FILE` writes one line per step, with five tab-separated fields: suite, step, `pass`, `fail` or `skip`, milliseconds, and detail. The last line of a suite is its `total` step.

## In CI

`release.yml` runs `packaged` and both `upgrade` forms on each release's own archives, on Linux and macOS, before it publishes the release. `check.yml` runs the end-to-end tests on `main`, each night and on a manual run.
