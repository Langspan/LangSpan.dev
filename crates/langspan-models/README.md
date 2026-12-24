# Model checks over the real core

`tests/task_ledger_model.rs` checks a swarm's task ledger with [`stateright`](https://www.stateright.rs). Every step runs through the real `langspan_core::decide`, `apply` and `expiry_events`. The search explores every reachable state up to a bounded depth and prints how many it saw.

The checks live in their own crate, so `stateright` is compiled only for this crate's tests and never for `langspan-core`'s. The full lane runs them, and `.github/workflows/dst-nightly.yml` runs them every night on main.
