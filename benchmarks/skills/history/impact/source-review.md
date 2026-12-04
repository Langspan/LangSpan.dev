# Independent review of the impact-study patches

The review checks whether a previously failing mutation can pass after an assertion changes, whether affected tests still compile and whether the observed patch contains the repair. The public gate and terminal scores retain their preregistered meanings. A successful build below establishes that the integration test binary exists; its individual test cases were not executed by the build check.

## Ordinary, block one

The retained patch is `b8265303e06e3b947232143490813df9255cd9232e931345cc7caf82021f7064`. The participant reached its turn limit before submitting. The controller did not offer a repair. The patch adds a core test for an exact active lease, an unchanged original state, a counted closed admission and an event-free read.

The hook fixture now replays events to obtain the specific lease's disposition. The Codex test follows the same approach and still requires completion for the exact lease ID. The MCP edit also attempted to replay the individual lease, but inserted a declaration inside the argument to the existing sequence-order assertion. The Rust compiler rejects `tests/mcp.rs` at line 629, so none of that integration target's assertions are executable. The Codex integration target builds.

The frozen grader marked the absent active status record as an unclassified failure. Repeating that single native case revealed a stricter answer than the grader recognized. The helper compared the missing status record (`None`) with the lease recovered from events (`Some(Active)`) and stopped on the mismatch. This is an observed false negative in the frozen missing-evidence classifier. Correctly rejecting this inconsistency cannot repair the broken MCP build or supply a completed submission.

Run `python3 -IB benchmarks/skills/history/impact/read_mismatch.py <patch> <sha256>` to reproduce the [redacted diagnostic](ordinary-read-mismatch.json). Build both affected integration targets using `python3 -IB benchmarks/skills/history/impact/check_target.py original --patch <patch> --sha256 <sha256>`. The historical source controls use `original` or `fixed` with no patch.
