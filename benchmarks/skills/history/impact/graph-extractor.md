# Historical Rust status queries

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The extractor at `988dd7a4` recovers three Rust enum variants and six written receiver calls in the unchanged fb4a60ac archive. The baseline at `64de3833` returned no definitions for `Status` and no callers for the hook fixture's `lease_status` method. Both indexes covered 107 of 107 recognized files. [Captured CLI results](graph-extractor.json)

| Query | Before | After |
|---|---|---|
| Definition of Status | 0 definitions | Command::Status (line 1983), CommandWire::Status (2365), and Outcome::Status (2420) in crates/langspan-core/src/lib.rs |
| Detailed definition of lease_status | The method declaration with 0 callers | The same method and six sites in tests/hook.rs at lines 219, 280, 281, 308, 325 and 379 |

Three declarations share the same spelling. Showing the declaring enum in each signature lets a reader distinguish them. All six method expressions occur in assertion operands, which the Rust grammar originally left opaque as macro tokens. The extractor parses assertion conditions and comparison operands and records calls written there. A malformed semicolon-separated token sequence, an arbitrary macro, a message argument and text inside a string each contribute zero call sites in regression controls. Two different methods with the same name can still have the same candidate callers. The index does not type-check the receiver, expand a macro, or infer the lifecycle assertion’s engineering meaning.

The original lexical fallback found all six locations independently. The latest result removes the need for that search on this fixture. This offline control measures what a source query returns. It adds no participant trials or evidence that an agent used the returned sites. The historical cue and participant outcomes remain frozen. [Original discovery](preedit-evidence.md)

| Local measurement | Baseline | Candidate |
|---|---:|---:|
| Status JSON response | 248 bytes | 951 bytes |
| Status median CLI elapsed | 2.78 ms | 2.66 ms |
| lease_status JSON response | 727 bytes | 846 bytes |
| lease_status median CLI elapsed | 2.90 ms | 2.62 ms |
| Registration to observed full index | 999 ms | 1037 ms |

The additional response bytes carry the definitions and caller locations. These elapsed times do not measure model latency, time saved by a developer or the sustained cost of reindexing a large installation.

## Reproduction

Build the release CLI from each product revision with Cargo, then run both executables against the same source archive. The harness registers a workspace with a new private daemon for each binary. Eleven CLI invocations per query include process startup, IPC and serialization after the full index is current. Reply sizes count the entire JSON line in bytes. Index-ready time includes registration and polling. The wall-clock observations come from one machine and one before/after order.

```sh
python3 -IB benchmarks/skills/history/impact/graph_extractor_control.py \
  /path/to/baseline/langspan /path/to/candidate/langspan > /tmp/graph-extractor.json
```
