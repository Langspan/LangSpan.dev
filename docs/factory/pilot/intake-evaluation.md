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

## Repository gate and draft follow-up

At `0e52e53d` the team coordinator recorded the intake contract passing on Git tree `5d3bed85e65f53fd6358f963c1975e9ddb659e9d`. The broader local macOS gate had these outcomes on that candidate:

| Run | Executed | Passed | Failed | Skipped |
| --- | ---: | ---: | ---: | ---: |
| Full workspace suite | 3,508 | 3,505 | 3 | 41 |
| Full workspace suite with a fresh temporary directory | 3,508 | 3,507 | 1 | 41 |

The first run failed `a_named_session_is_not_told_of_work_from_before_a_restart` (scratch directory already existed), `remember_and_handoff_take_the_running_session_too` (expected successful child exit) and `the_coordinator_chains_waiting_events_in_the_background_and_logs_progress` (missing completion log line). All three passed individually. Only the event-log case failed again in the second full run. Both full checks stopped at the test stage. The factory branch changes none of those tests or their production components.

**Draft engineering handoff.** Investigate the completion boundary of the event-log chaining test under concurrent suite load on macOS. The database transaction commits before the completion log is emitted. The test waits for the database state and kills the child before inspecting stderr. This is a source-supported race hypothesis. Verify both final database integrity and the completion record while the process is alive, and retain a negative control that omits the record. A targeted pass alone is insufficient to clear this gate. [Store ordering](../../../src/store/chain.rs) · [Integration case](../../../tests/event_log_coordinator.rs)

A December 3 issue search for `"event_log_chained"` returned no matches. The existing [flaky-test tracking issue](https://github.com/Langspan/LangSpan.dev/issues/1134) did not list these three names when inspected. The follow-up is a local draft for the engineering owner. The factory is verified for its stated intake cases and remains unreleased.
