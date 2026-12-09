# Preserve the observation each consumer needs

A bounded status response can answer “which admissions are active?” A count of closed admissions cannot answer “did *this* admission complete?” Before narrowing a response, follow a representative field through the wire encoder, CLI, MCP, hook and any test helper that interprets it. A capped graph search supplies leads. Check method calls inside macros and string-keyed accesses in fixtures with a source search as well.

| Consumer | Evidence its decision needs | Counterexample for the candidate |
| --- | --- | --- |
| Status display | Active IDs and closed counts for the correct owner | Two owners each have one closed admission. Swapping their identities can leave totals unchanged. |
| MCP and Codex completion | A completion for the requested admission | Expire one admission while completing a different one. A positive closed count alone cannot distinguish them. |

Keep the original assertions under the grader's control. A changed helper is part of the candidate. Reconstruct the same histories and check the reported ID, owner and disposition independently, including missing evidence. A compatible design can retain an exact lookup or recover a disposition from recorded events. Confirm historical coverage, ordering and side effects before relying on replay. Run the actual native cases and their controls against the same candidate as the focused workload.
