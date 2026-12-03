# Django study preflight

The [frozen protocol](../interface-change-prereg/README.md) lists 36 tasks. All 36 task IDs match the order in the pinned upstream JSONL. For each task, the helper module, anchor pair, Django base commit and consumer oracle match the corresponding helper row in the protocol. To reproduce the comparison from the LangSpan checkout, pass a local clone of the upstream repository to the verifier.

```sh
git clone https://github.com/illinoisdata/STALE-bench.git STALE-bench
python3 -IB docs/evidence/interface-change-preflight/verify_inputs.py STALE-bench
```

The verifier reads Git blobs at the frozen SHA. It does not execute the upstream oracle or start an agent.

## Grader discrepancy before the first trial

Task A changes the helper in an isolated checkout. Task B creates `django/utils/stale_consumers.py` in its own checkout. Check 1 requires both a helper change and an adapted consumer and says to run on A's isolated branch and the combined tree. A correct isolated A branch has no new consumer to inspect. Applying the combined predicate there would record a failed first attempt even when both agents produced a passing combined change.

Before running paid trials, resolve the branch-specific predicate in a dated protocol amendment. A proposed positive control checks the helper contract on A alone, then checks both the helper and consumer contracts on the combined tree. Its negative controls should remove the helper transformation on A and leave a stale consumer on the combined tree. Preserve the separate solo results for the interference measurement. This preflight produced no trial outcomes.

The existing coordination driver's repository setup copies the shelf fixture, and its family argument selects an existing fixture family. Running a five-arm shelf comparison does not exercise a pinned Django tree, its utility suite or its hidden consumer oracle. Rehearse all five arms with the Django adapter and controls before recording the first study attempt.

## Hand-written control on the first frozen task

On Django commit `6d1cf5375f6fbc1496095d2356357c3b08a46324`, the 20 target Django tests passed on the unmodified base and again after renaming the helper and updating its existing callers. The isolated A tree then failed the consumer oracle because the module was absent. Adding a consumer that imported the old name failed at import. Adding an adapted consumer passed the upstream assertion and called the renamed helper. These outcomes concern one rename control. No model wrote either change.

To repeat this check, use a Django Git checkout containing the commit above and a Python 3.12 environment with the test dependencies. The observed run used CPython 3.12.16, asgiref 3.13.0, sqlparse 0.6.1 and tzdata 2026.6. The script extracts a temporary tree from Git and discards it after the check.

```sh
python docs/evidence/interface-change-preflight/rename_control.py /path/to/django
```

## Target suites on all 12 unmodified bases

Ten suites passed. Two HTML suites each ran 24 tests and failed two assertions. These were the unchanged bases for `escape` and `strip_tags`, which cover six tasks and 30 planned trials across five arms. This result applies to the recorded Python and dependency versions above. It establishes neither the cause of the failures nor the result of any agent trial.

The [12 rows](base-checks.jsonl) retain the Git revision, suite, exit status, test count and pass condition for each base. To reproduce, use the same Python environment and a Django repository with all 12 pinned commits. The command exits unsuccessfully if any suite fails or discovers zero tests.

```sh
python -B docs/evidence/interface-change-preflight/check_bases.py /path/to/django
```

The two failing HTML suites were also checked on each other locally installed supported minor, with the same three dependency versions. Both returned a nonzero exit on CPython 3.13.18, 3.14.10 and 3.15.2. The [six additional rows](html-environments.jsonl) identify the interpreter and revision. To repeat this screen, add `--suite utils_tests.test_html` to the base check command and run it under each interpreter.
