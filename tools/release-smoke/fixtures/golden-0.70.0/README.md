# Golden store from LangSpan 0.70.0

`release-smoke upgrade` restores this store and checks that a candidate binary reads it, runs `doctor` and `replay` cleanly, and keeps its event chain intact. `release-smoke perf` times `replay` on it.

## Files

- `state.tar.gz` holds `state.sqlite3`: the coordinator's store, with the event log, receipts and snapshots. Its schema version is 4. No `config.json` was written, because the run changed no setting.
- `fixture.tsv` names the release that wrote the store and the workspace root it recorded. The upgrade test moves workspace `app` from that root to its own checkout with `langspan workspace move`.

## What the store holds

The 0.70.0 coordinator recorded these, in a scratch `HOME`:

- workspace `app`, with a landing policy;
- session `golden`, with an intent;
- a note;
- a decision;
- a pending message;
- one commit landed through the gate onto a local bare remote.

The `events verify` step reported 21 chained events.

## How it was produced

It was made on 23 December 2026, on macOS arm64, with the Homebrew copy of the released binary.

- The binary's SHA-256 is `1690f4d4f7d9bf514185f19cb94c6c30c1922f6e26100fe39210bb5fb069e836`.
- It is byte-identical to `langspan` in the `v0.70.0` release's `langspan-v0.70.0-aarch64-apple-darwin.tar.gz`, whose SHA-256 is the one the Homebrew formula names.

The steps below were run by a script, not by `golden` itself, and the local bare remote was cloned from the checkout instead of filled from it. To make a fixture with the tool, from the repository root:

```sh
cargo build --locked --manifest-path tools/release-smoke/Cargo.toml
target/debug/release-smoke golden \
  --binary "$(brew --prefix langspan)/bin/langspan" \
  --out tools/release-smoke/fixtures/golden-VERSION
```

Here `target` is the Cargo target directory. Then add this README.

`golden` runs every command with an empty environment and a fresh `HOME` under `/tmp`, and it never touches a running coordinator.

1. It starts the released binary's coordinator in its default state directory.
2. It records the items above.
3. It stops the coordinator.
4. It checkpoints the write-ahead log so that `state.sqlite3` holds every page, then compacts the file. It uses `sqlite3` with `PRAGMA wal_checkpoint(TRUNCATE)`, `journal_mode=DELETE` and `VACUUM`.
5. It packs the file into `state.tar.gz` with owner and group 0 and no names, so the archive names no user or group of the machine that made it. On bsdtar that is `--uid 0 --gid 0 --uname '' --gname '' --no-xattrs --no-mac-metadata`; on GNU tar it is `--owner=0 --group=0 --numeric-owner --no-xattrs`. Then it reads the archive's tar headers back and fails if an owner or group field holds a name or any field equals `$USER`.

The source index, sockets, locks and gate logs are left out.

To make a fixture for a later release, run the same command with that release's binary and a new `--out` directory. Then point `release-smoke upgrade --fixture` at it.
