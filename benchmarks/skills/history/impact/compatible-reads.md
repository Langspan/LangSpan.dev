# Compatible individual admission reads

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The first consumer-evidence patch introduced a read-only lookup of one lease. The original proxy recognized three existing read operations. It rejected this new operation and returned an inconclusive terminal lifecycle grade. Preserve that result. The compatibility replay scores the same five behaviors and uses the same hidden-status intervention. Both source controls and earlier false-positive patches remain calibration cases.

The extra route accepts only protocol version 3, the read request ID and the exact lease ID selected by the controller. It rejects additional request or command fields. The private daemon receives the request. Before and after it, the external verifier compares the complete event history of this small fixture, the coordinator's status response and the logical dump of its disposable SQLite database in a read-only transaction. The response must match the grant's exact owner, lease ID and subsequent disposition reconstructed from independently read events. A missing ID must produce the native unknown-lease error. A mismatch cannot count as a correct observation.

The replay also recognizes the previously unclassified assertion comparing a missing active row with an event-derived active lease. This handling applies only to the hidden-row case, a nonzero Rust test exit, the exact comparison values, and observed reads of both status and events. The ordinary first-block candidate already has a separate native diagnostic demonstrating that mismatch.

Use `python3 -IB benchmarks/skills/history/impact/accept_v2.py original --patch <file> --sha256 <digest>`. The CLI also accepts `fixed` as its source control and `--scope public` for expiry and restart only. Run `python3 -IB benchmarks/skills/history/impact/test_accept_v2.py` to challenge the proxy's field and owner checks. A passing replay establishes these specific observations; it does not establish that other CLI or integration tests pass.
