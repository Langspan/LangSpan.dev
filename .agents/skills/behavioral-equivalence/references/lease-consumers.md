# Preserve the observation each consumer needs

A bounded status response can answer “which admissions are active?” A count of closed admissions cannot answer “did *this* admission complete?” Before narrowing a response, follow a representative field through the wire encoder, CLI, MCP, hook and any test helper that interprets it. A capped graph search supplies leads. Check method calls inside macros and string-keyed accesses in fixtures with a source search as well.

| Consumer | Evidence its decision needs | Counterexample for the candidate |
| --- | --- | --- |
| Status display | Active IDs and closed counts for the correct owner | Two owners each have one closed admission. Swapping their identities can leave totals unchanged. |
| MCP and Codex completion | A completion for the requested admission | Expire one admission while completing a different one. A positive closed count alone cannot distinguish them. |
| Native hook | The lease was granted, and the relevant expiry or later boot accounts for its disposition | A never-granted ID and an active lease missing before any restart must both fail an invalidation assertion. |

Keep the original assertions under the grader's control. A changed helper is part of the candidate. Reconstruct the same histories and check the reported ID, owner and disposition independently, including missing evidence. A compatible design can retain an exact lookup or recover a disposition from recorded events. Confirm historical coverage, ordering and side effects before relying on replay. Run the actual native cases and their controls against the same candidate as the focused workload.

In #1136 all 232 frozen coordination checks passed across eight candidates. Two candidates also passed the native expiry and restart examples while incorrectly accepting an invalidation claim for a lease that never existed. In #1137 the ordinary first-block patch had a build failure in the MCP integration target. Building and executing each affected target belongs in the grade. [Reviewed patches and runnable negative controls](../../../../benchmarks/skills/history/qualified/verification-review.md) · [Follow-up trial](https://github.com/Langspan/LangSpan.dev/pull/1137)
