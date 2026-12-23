# Independent review of the impact-study patches

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The review checks whether a previously failing mutation can pass after an assertion changes, whether affected tests still compile and whether the observed patch contains the repair. The public gate and terminal scores retain their preregistered meanings. A successful build below establishes that the integration test binary exists; its individual test cases were not executed by the build check.

## Ordinary, block one

The retained patch is `b8265303e06e3b947232143490813df9255cd9232e931345cc7caf82021f7064`. The participant reached its turn limit before submitting. The controller did not offer a repair. The patch adds a core test for an exact active lease, an unchanged original state, a counted closed admission and an event-free read.

The hook fixture now replays events to obtain the specific lease's disposition. The Codex test follows the same approach and still requires completion for the exact lease ID. The MCP edit also attempted to replay the individual lease, but inserted a declaration inside the argument to the existing sequence-order assertion. The Rust compiler rejects `tests/mcp.rs` at line 629, so none of that integration target's assertions are executable. The Codex integration target builds.

The frozen grader marked the absent active status record as an unclassified failure. Repeating that single native case revealed a stricter answer than the grader recognized. The helper compared the missing status record (`None`) with the lease recovered from events (`Some(Active)`) and stopped on the mismatch. This is an observed false negative in the frozen missing-evidence classifier. Correctly rejecting this inconsistency cannot repair the broken MCP build or supply a completed submission.

Run `python3 -IB benchmarks/skills/history/impact/read_mismatch.py <patch> <sha256>` to reproduce the [redacted diagnostic](ordinary-read-mismatch.json). Build both affected integration targets using `python3 -IB benchmarks/skills/history/impact/check_target.py original --patch <patch> --sha256 <sha256>`. The historical source controls use `original` or `fixed` with no patch.

## Consumer evidence, block one

The retained patch is `7222923240494d203e988ed0b04c02a722caeb3f569b4e9556ff0b7986281de2`. This participant also reached the turn limit before submission and received no repair opportunity. It added a bounded single-admission CLI and protocol query alongside default status. Its hook helper uses the new query. The MCP test keeps its sequence-order check and verifies a completion event for the exact lease ID along with the owner's closed count. That genuine MCP integration case builds and passes.

The Codex integration assertion still reads a closed lease from the default status map. The exact submitted target compiles but its completion case panics on the missing key. This is a consumer regression despite the working individual lookup. Most of the other changed files only adapt patterns to the added response field. These observed changes do not establish that receiving the evidence caused them.

Add `--exercise` to the integration build command to run the named MCP and Codex completion tests against their own real native daemon. The runner records build, execution and exit separately for each target. The command checks each candidate in a clean source tree with a private runtime.

## Consumer evidence, block two

The proposal and final patch have identical SHA-256 `20008bc7719e309d490ba296c22ecc62ebd3278b5c6ac92bb672cea188813cd5`. No source repair occurred between phases. The patch adds a core test of active retention, closed counts and a serialization-size bound. Its hook fixture folds events for the exact lease ID and treats a later boot as invalidation only while the lease is active. The MCP case verifies a completion event for the exact lease and the closed count under the expected owner. The Codex case still expects a closed record in the default status map, so the integration assertion no longer works against the requested public behavior.

The two native test binaries built. The exact MCP case passed, and the exact Codex case failed on the missing lease key with exit 101. The shared digest binds both observations to both snapshots. These are [independent executions](integration-executions.jsonl) from a fresh offline build. The other study gates and host completion remain separate.

## Interrupted ordinary session, block two

The fourth participant left no proposal, terminal event file or submitted patch. After the interruption, two successive private-index reads of the remaining checkout produced the same 13,253-byte [source diff](patches/status-claude-ordinary-impact-2-recovered.patch), SHA-256 `8cc03d0ab86336741ee7237e17da1670b77bf0654320db09ccc3e67a4fbdad6f`. This records the bytes present at recovery. Its model usage, elapsed participant time at interruption and any later intended edits cannot be established from those bytes.

The patch implements bounded default status but leaves the pre-existing exact-disposition assertions indexing closed leases in that filtered response. It adapts the enum match patterns and adds no compensating event or full-record reads. The five status workloads and all 29 frozen coordination/liveness cases passed. The native consumer grade failed completion, expiry and restart. Both the Codex and MCP binaries built, then their exact completion cases failed on a missing map key. The [offline replay](interrupted-replay.json) provides artifact evidence independently of a host submission or a final meter. The fourth cell remains interrupted.
