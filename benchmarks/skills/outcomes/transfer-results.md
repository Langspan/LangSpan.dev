# Transfer results

Frozen controller `6afb16ea0d52`. Each arm has 12 assigned attempts across six tasks and two native hosts. A delivery requires submission and a pass on every independent component.

| Host | Arm | Assigned | Submitted | Delivered | Public passed, sidecar failed¹ | Final bytes verified |
|---|---|---:|---:|---:|---:|---:|
| claude | instructions | 6 | 6 | 6 | 0 | 6 |
| claude | preflight | 6 | 6 | 6 | 0 | 6 |
| codex | instructions | 6 | 6 | 6 | 0 | 6 |
| codex | preflight | 6 | 6 | 6 | 0 | 6 |
| both | instructions | 12 | 12 | 12 | 0 | 12 |
| both | preflight | 12 | 12 | 12 | 0 | 12 |

¹ Among submitted trees. Integrity additionally requires tests that kill three policy mutants and accept the reference implementation.

| Arm | Calls | Median elapsed s² | Known tokens (reporting calls/all) | Known USD (reporting calls/all) |
|---|---:|---:|---:|---:|
| instructions | 31 | 12.6 | 257,628 (31/31) | 0.2909 (19/31) |
| preflight | 29 | 11.4 | 198,658 (29/29) | 0.3727 (23/29) |

Instructions had an executed baseline before the first edit in 6/12 edited trees.

Preflight had an executed baseline before the first edit in 12/12 edited trees.

| Host | Arm | Model calls | Baseline before first edit |
|---|---|---:|---:|
| claude | instructions | 19 | 0/6 |
| claude | preflight | 23 | 6/6 |
| codex | instructions | 12 | 6/6 |
| codex | preflight | 6 | 6/6 |

² Elapsed time per recorded trial includes automatic preflight in that arm. Hidden grading follows the trial. Attempts ran concurrently. Missing usage is excluded from known totals.

Of 12 host/task pairs, both arms delivered in 12, instructions alone in 0, preflight alone in 0, and neither in 0.

| Host | Task | Arm | Unsuccessful outcome |
|---|---|---|---|
| — | — | — | All assigned attempts delivered |

Both arms reached the delivery ceiling on these tasks. There were no unsuccessful submissions or attempts. These results cannot distinguish differences in recovery or general delivery effectiveness.

Final hashes and isolated component outcomes reconciled on 24 produced or submitted trees. The JSONL retains each assigned cell, including its disposition, evidence, usage coverage, and grade for unsubmitted work where available.

This paired comparison concerns six small text-mediated contracts and one attempt per cell. Automated preflight supplies a baseline by design. Neither its presence nor an all-green public check establishes understanding, field productivity, or generalization to production work.
