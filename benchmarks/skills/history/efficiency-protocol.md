# Interpreting accepted work per million tokens

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

Within a host and historical task, divide the number of independently accepted repairs by **all provider-reported input and output tokens consumed by the assigned attempts**, including verification and repair turns inside the session. Multiply by one million. Cache accounting follows that native host's meter. Keep warm build preparation, enrollment, rubric development and independent grading costs separate. The unit is one accepted repair to the task per fresh attempt. Four repeated solutions to the same historical defect do not represent four different production changes.

Show numerator, assigned/attempted cells, scored count, total and missing usage. Include unsuccessful attempts. Provider failures with unknown usage or unavailable final evidence preclude a full rate; publish known subtotals. A zero-success baseline gives no finite gain ratio. Compare only the same host, task and authorized budget. A point ratio above two would be exploratory here. The screening rule selects a failing baseline; it can exaggerate a treatment contrast. Confirm on separately frozen tasks, freshly randomized matched baseline/control runs and enough independent defects to measure uncertainty before adopting a change. A trial from one task cannot give a cross-task confidence interval.

A candidate must meet the precommitted protected correctness contract. Reject promotion on efficiency alone if critical violations or human repair increased; report unknown rates explicitly. Operator setup and independent grading are outside trial interventions. Report a zero only where instrumentation observed the relevant opportunity. Missing host cost is unknown. Distinguish provider-reported cost estimates from subscription billing.

Run `python3 -IB benchmarks/skills/history/efficiency.py benchmarks/skills/history/native-results.jsonl` once the native ledger is present.
