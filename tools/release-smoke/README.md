# release-smoke

`release-smoke` tests the artifact LangSpan ships, not the tree `cargo test` builds (issue #1409, Part A). It has one command:

- `release-smoke packaged` installs a candidate the way the npm package does and runs it end to end.

This crate is its own Cargo workspace, so a plain `cargo test` at the repository root never builds it. Every command runs on macOS and Linux.

## The packaged smoke test

```sh
cargo build --release --locked --bin langspan
cargo run --locked --manifest-path tools/release-smoke/Cargo.toml -- \
  packaged --binary target/release/langspan --report packaged.tsv
```

It needs `node` (18 or later), `npm`, `git`, `tar` and `script` on `PATH`, and it makes no network request unless you ask for `--upgrade-from latest`.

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
- runs `land` on a commit before anybody agreed to it: it must refuse with exit status 1 and that reason, and the bare remote must not move;
- agrees as a person does: runs `langspan setup` and, in the repository, `langspan line on`, and types `y` to each in a terminal that `script` opens;
- lands the commit onto the bare remote through the gate;
- runs `replay`;
- sends the hook calls of two sessions that edit one file, to a coordinator of their own: the second is refused with the conflict notice while the first holds the file and admitted afterwards, and nothing is left behind;
- times `--version` and `replay`, last, so that a slow run does not hide a fault in another step;
- stops the coordinator.

The test fails if any of these happens:

- the npm tarball or the release archive lacks a packaged file, or holds one outside its allowlist (`NPM_REQUIRED`, `ARCHIVE_REQUIRED`), such as a source map;
- the median of 9 starts exceeds 20 ms or the median extra time for `replay` exceeds 10 ms;
- `land` works without the yes, or fails for another reason;
- the second session is not refused and then admitted, or its coordinator or files stay behind;
- the release archive packs `langspan` without every execute bit, which `install.sh` and Homebrew would install as packed;
- an installed file is not executable;
- the installed command or binary resolves outside the new `HOME`;
- `doctor` or `replay` prints a path outside the scratch directory;
- any command, or the coordinator's log, prints the host's own home directory. A `PATH` entry the test passed in, such as an nvm copy of `node`, does not count.

LangSpan takes the yes only from a person. When an agent runs this test, `line on` refuses and the test fails at `agree`: run it in CI or in a terminal of your own. On the macOS runners nobody can give the yes, because a shell that `launchd` started stands above every step: there `agree` must be refused and `land` is reported as skipped, so the packed macOS program does not land in CI, and `tests/land` covers landing on macOS.

A failed run keeps its scratch directory and prints its path.

For a release's own archives, as the release workflow builds them, give the directory that holds `SHA256SUMS` and the archives. Add `--npm-tarball` to test a tarball that was already packed from that `SHA256SUMS`:

```sh
release-smoke packaged --release-dir dist --npm-tarball langspan-0.57.0.tgz --report packaged.tsv
```

With `--release-dir`, the release archive must also hold `LICENSE`, `NOTICE`, `README.md`, `CHANGELOG.md` and `THIRD-PARTY-LICENSES.html`. With `--binary`, the test builds the archive itself, so it does not check the notices file.

## The upgrade

`--upgrade-from latest` also installs the candidate over the version people have now. It asks npm which version is `latest` and installs exactly that one, as a person does: npm checks the package, and the package's `install.js` checks the program it downloads. `--upgrade-from FILE` takes an older program instead and needs no network.

A version before 0.71.0 is never installed, because its setup registers a login service for the real user. The report then has `upgrade` as `skip`, with the reason.

In a `HOME` of its own, the older version is set up for Claude Code. Two sessions start, one of them reads and edits a file and sends a message, and the coordinator stays running. Then npm puts the candidate in its place. The `upgrade` step fails unless:

- the next hook, called as the older version's setup wrote it, answers within the 5 seconds the host waits;
- one coordinator runs within a minute, and the next edit is admitted. If the older one goes on, as it does when both speak the same protocol, `doctor` must name it;
- the sessions, the edit and the message are still known;
- `uninstall --apply` prints the `rm` command for the state directory, and `uninstall --purge --apply` leaves no process, no file and no line of either version.

## The time limits

`startup-time` and `replay-time` run the installed binary itself, without the npm wrapper. Each step skips its first run to allow for the operating system's first-run checks. For `replay-time`, each round runs `--version` followed by `replay`. We subtract the first time from the second, count negative differences as zero and take the median of the 9 differences. The limits are `STARTUP_LIMIT` and `REPLAY_LIMIT` in `src/packaged.rs`. To change one, measure on the release's runners and leave room for a slow one.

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
- a candidate installed over an older version in use passes `upgrade`; the older one is the program in `LANGSPAN_SMOKE_OLDER`, or else the candidate itself;
- a fixed time of 21 ms fails at `startup-time` and a fixed difference of 11 ms fails at `replay-time`.

## The report format

`--report FILE` writes one line per step, with five tab-separated fields: suite, step, `pass`, `fail` or `skip`, milliseconds, and detail. The last line of a suite is its `total` step.

## In CI

`release.yml` runs `packaged` on each release's own archives, on Linux and macOS, before it publishes the release. `check.yml` runs the end-to-end tests on `main`, each night and on a manual run.
