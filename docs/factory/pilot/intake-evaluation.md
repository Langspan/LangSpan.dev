# Intake acceptance and adverse controls

Before the implementation existed, an independent worker committed the original four acceptance tests in `1e2e78ec`. They exercised seven subprocess calls and failed on the missing command. The same tests passed on the first inspected candidate. The authority choices were agreed with the implementer beforehand. The frozen commit provides auditability. The shared checkout and a single owner provide no credential separation.

The cases used a small spelling fix, a strategic dashboard-retirement suggestion, release preparation, whitespace, invalid UTF-8, and invalid route and authority values. For each invocation the caller's checkout was initially empty. The submitted program received no credentials, wrote nothing into that checkout and left four command sentinels untouched. This observes the named tools and working directory only. A new external adapter would need its own isolation and tests.

Independent sensitivity testing then exposed two false positives. General instructions elsewhere in the brief could satisfy the loose evidence wording after the release step lost its claim verification. An output that silently downgraded every authority to research could also pass. We retained those results and added two tests for the actual authority and release handoff sections. They are post-implementation checks.

| Injected change to a disposable candidate | Frozen suite rejected it | Calibrated suite rejected it |
| --- | --- | --- |
| Omit the release claim/evidence mapping and publication approval step | No | Yes |
| Replace the requested authority and next step with research | No | Yes |
| Try to create a GitHub issue during intake | Yes | Yes |

Run `python3 -IB benchmarks/factory/test_intake.py -v` for the six final test methods (11 invocations). Run `python3 -IB benchmarks/factory/control_intake.py` to repeat all three mutations against the frozen and final graders. The fixtures block the candidate's GitHub command. The mutation runner verifies the digest of the original oracle, retained byte-for-byte as `frozen_intake.py`, and works from a source archive without Git history.

The tests establish that the candidate can preserve an idea, render scoped drafts and reject malformed input for these cases. Whether a recommendation accurately reflects customers, whether a duplicate search is complete, and whether someone authorized release require evidence outside the renderer. No participant time, cost or business impact is inferred from these checks.
