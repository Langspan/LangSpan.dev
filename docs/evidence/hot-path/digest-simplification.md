# One SHA-256 implementation for persisted IDs

At 4044eaae, LangSpan's hook and event chain used a private SHA-256 implementation. Its normal release dependency graph already included sha2 0.11.1 through the MCP server. The change removes the private padding, message schedule, compression rounds and constants. The same byte and lowercase hex interfaces remain. Cargo now names the existing crate directly with default features disabled. The complete all-target package, version and feature inventory compares byte for byte with the original. Cargo.lock adds one edge and no package versions.

A release build of each digest implementation produced the independently expected result on 782 byte strings. The inputs cover every length from zero through 259, block boundaries through 65,537, one million bytes and 512 seeded binary inputs. The framed inputs' SHA-256 was dcc28690941ceba17c63ba079503348332a78bbc992a905cc34c8225d580dedb. The file of expected digest lines had SHA-256 b91958ff62550d3ce0751adba466100798739ca7d7a1f3aa55daf54e6179c3c1. The published-vector test, including one million identical bytes, also passed.

The old and new release CLIs returned byte-identical JSON from `events verify` on the immutable checkpoint with 440,008 events. Both found zero unchained events, no broken sequence, and head 2fe2b5b1da1e0b1bd5c5844983919c1e95561eca4ebee3fce4b8c26a5bc34ef2. Ten event-chain integration tests passed, including compaction, truncated chains and restart. The measurements used an Apple Silicon Mac. Cross-platform runtime parity remains subject to platform CI.

```sh
python3 -I -B benchmarks/source-footprint/check-digests.py --old "$BASELINE_ROOT" --new "$CANDIDATE_ROOT" --artifacts "$FRESH_DATA"
cargo test --release --locked --lib ids::sha256::tests::matches_published_vectors -- --exact
cargo test --release --locked --test event_chain -- --test-threads=1
cargo tree --locked --edges normal --target all --prefix none --format '{p} {f}'
"$OLD_BIN" --state-dir "$READ_ONLY_BACKUP" events verify --json > "$FRESH_DATA/before.json"
"$NEW_BIN" --state-dir "$READ_ONLY_BACKUP" events verify --json > "$FRESH_DATA/after.json"
cmp "$FRESH_DATA/before.json" "$FRESH_DATA/after.json"
```

Report the physical change and the new direct dependency edge separately. The conservative reduction that excludes changes introducing any new direct edge gives this change zero credit toward halving owned production lines. This experiment does not measure prompt latency.
