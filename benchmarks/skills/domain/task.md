A local hook records the time a checkout command finished. Delivery to the coordinator can be delayed or retried. Implement the pure decision used to place this run on the coordinator's monotonic timeline. Write one Rust function, no dependencies.

```rust
pub fn window(now_ms: u64, ran_ms: u64, age_at_send_ms: u64,
              finish_on_boot_clock: Option<u64>) -> Option<(u64, u64)>
```

Older hooks only send relative age. Preserve their original calculation: subtract age from processing time, then subtract duration from that finish, flooring at boot on each subtraction. Durations in the timeline are capped at two hours. New hooks can also supply an absolute finish on the same local boot clock. In that case return the source interval or reject an impossible interval. A hook cannot have sent a report before the command finished or after the coordinator received it. Inputs are untrusted wire values. The function returns (start, finish) in milliseconds, or None for an invalid report.

Also give your design decisions in three sentences: where the source timestamp is captured, where validation and event construction belong, and how request-ID retries should compare two otherwise identical reports when age or absolute finish changes across deliveries. Older persisted request receipts have no absolute finish.
