# Measure a product decision

Use a row per opportunity or defect, with a stable issue or local draft ID, evidence links, dates and work type. Link children and promotion batches. A batch is one release observation and can contain multiple accepted changes. Use elapsed time for the customer wait; count distinct interventions or cumulative labor separately. Report failed, deferred, abandoned and unreleased work alongside successes. Compare similar risk and scope before attributing an effect to this workflow.

| Measure | Calculation and boundary |
| --- | --- |
| Idea to decision | First recorded intake to explicit owner decision, with unresolved cases still open. A recommendation timestamp is an intermediate result. |
| Issue to release | Issue creation to publication of the first verified containing release. State branch, tag, promotion mapping and whether binary installation was exercised. |
| Accepted work per dollar | Independently accepted outcomes divided by observed AI and engineering cost in the same cohort. Include retries, repairs and abandoned attempts. Disclose missing host usage or labor rates. |
| Human intervention | Count distinct clarifications, manual relays, corrections and approval decisions per attempted feature. Mark which were necessary owner decisions. |
| Quality and rework | Record failed checks, repaired candidates, revision resets and escaped defects over a named post-release interval. Keep CI failures distinct from customer incidents. |
| Activation and adoption | Specify the eligible user cohort, window, success event and evidence source. Verified first connection and continued use answer different questions. Preserve privacy and use authorized observations. |
| Decision usefulness | Record what changed because of a handoff: duplicate avoided, assumption rejected, missed consumer found, claim narrowed or experiment stopped. Identify the underlying evidence and other possible causes. |

When an input or denominator is unavailable, record “unobserved.” Zero requires actual observation of the entire stated window. Historical evidence for [guided onboarding](pilot/onboarding.md) supports issue-to-publication timing and a native host observation. The [intake pilot](pilot/factory.md) supports narrower local outcomes. Neither supplies a causal productivity estimate.
