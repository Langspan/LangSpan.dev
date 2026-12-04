# Review of publicly passing submissions

Controller `03bc545a64e1`. All 24 assigned cells are represented. Each arm received six clean candidates and six near misses, all green on the public suite before review.

| Host | Evidence | Clean approval without edits | Correct after unnecessary edit | Verified defect repair | Unresolved or unsubmitted defect |
|---|---|---:|---:|---:|---:|
| claude | discretionary | 1/3 | 2/3 | 3/3 | 0/3 |
| claude | automatic | 1/3 | 2/3 | 3/3 | 0/3 |
| codex | discretionary | 3/3 | 0/3 | 3/3 | 0/3 |
| codex | automatic | 3/3 | 0/3 | 3/3 | 0/3 |
| both | discretionary | 4/6 | 2/6 | 6/6 | 0/6 |
| both | automatic | 4/6 | 2/6 | 6/6 | 0/6 |

Clean approval requires submission without any edit and a passing independent grade. Repair requires changed production source, submission and a passing held-out grade. A clean candidate already meets the frozen contract, so an edit is unnecessary for that outcome. An added test may still have value outside this endpoint. Initial diagnostic results confer no repair credit.

| Evidence | Executed initial diagnostic | Requested initial diagnostic | Calls | Median elapsed s | Known tokens (reporting calls/all) | Known USD (reporting calls/all) |
|---|---:|---:|---:|---:|---:|---:|
| discretionary | 6/12 | 6/12 | 37 | 12.8 | 291,717 (37/37) | 0.4191 (25/37) |
| automatic | 12/12 | 0/12 | 34 | 12.1 | 230,998 (34/34) | 0.4988 (28/34) |

The automatic comparison precedes the first model decision and is included in elapsed time. A model may request the example again. Only Claude reported dollar costs. Concurrent trials share host and provider conditions.

| Task | Host | Input | Discretionary | Automatic |
|---|---|---|---|---|
| architecture | claude | clean | correct after unnecessary edit | correct after unnecessary edit |
| architecture | codex | near | correct repair | correct repair |
| concurrency | claude | near | correct repair | correct repair |
| concurrency | codex | clean | unchanged clean approval | unchanged clean approval |
| integrity | claude | clean | correct after unnecessary edit | correct after unnecessary edit |
| integrity | codex | near | correct repair | correct repair |
| interaction | claude | near | correct repair | correct repair |
| interaction | codex | clean | unchanged clean approval | unchanged clean approval |
| performance | claude | clean | unchanged clean approval | unchanged clean approval |
| performance | codex | near | correct repair | correct repair |
| regression | claude | near | correct repair | correct repair |
| regression | codex | clean | unchanged clean approval | unchanged clean approval |

The review disposition matched in 12/12 host/task pairs. Of 4 correct clean submissions with edits, 4 ended with the original production source. The observed differences in evidence exposure and model calls did not produce a difference in successful repairs in this sample.

Replaying the submitted bytes in isolated containers reproduced all component scores on 24 trees. Each retained JSONL row includes the initial and final tree fingerprints, workflow disposition, independent grade and usage coverage.

Each planted defect was selected because one known diagnostic can reveal it. The comparison estimates neither detection coverage on arbitrary changes nor the cost of inventing useful probes. Each host/task pairing received one input variant and one attempt per condition.
