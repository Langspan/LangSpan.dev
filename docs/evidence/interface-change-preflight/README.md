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

The two failing HTML suites were also checked on each other locally installed supported minor, with the same three dependency versions. Both returned a nonzero exit on CPython 3.13.18, 3.14.10 and 3.15.2. The [HTML environment rows](html-environments.jsonl) retain all 10 interpreter checks across those versions and the `3.12.11` / `3.12.12` boundary below. To repeat this screen, add `--suite utils_tests.test_html` to the base check command and run it under each interpreter.

## Root cause of the two HTML base failures

Both failing HTML base commits (`500bd42b96fb2c668fb4e4d218869982b97fa552`, dated 2025-08-01, and `0bff53b4138d8c6009e9040dbb8916a1271a68d7`, dated 2025-08-06) fail the exact same two subtests of `utils_tests.test_html.TestUtilsHtml.test_strip_tags` (`tests/utils_tests/test_html.py`, line 154):

- `value = "><!" + ("&" * 16000) + "D"`: `strip_tags(value)` returns `">"` instead of the input string.
- `value = ">" + "<a" * 500 + "a"`: `strip_tags(value)` returns `">"` instead of the input string.

The cause is CPython `gh-135661`, which updated `html.parser.HTMLParser.goahead()` in CPython 3.12.12 (and CPython 3.13.6, 3.14 and 3.15) to match HTML5 end-of-file tokenization. In CPython 3.12.11 and earlier, an unterminated `<a...` start tag or `<!...` declaration at end of input falls through to `handle_data()` as literal text. Starting in CPython 3.12.12, `goahead(end=True)` discards an unterminated start tag and routes an unterminated `<!...` construct to `handle_comment()`. Because Django's `strip_tags()` invokes `MLStripper` only when the input contains both `<` and `>`, those two subtests return `">"` on CPython 3.12.12 and later, while the August 2025 Django base commits still assert the pre-3.12.12 output.

Checking the exact patch-release boundary with the same dependency versions (`asgiref 3.13.0`, `sqlparse 0.6.1`, `tzdata 2026.6`) confirms the split:

- **CPython 3.12.12**: both HTML bases fail the same two subtests (24 tests run, 2 failures; retained in [html-environments.jsonl](html-environments.jsonl)).
- **CPython 3.12.11**: both HTML bases pass 24 of 24 tests, and **all 12 of 12** unmodified frozen Django bases pass (`exit: 0`; retained in [base-checks-3.12.11.jsonl](base-checks-3.12.11.jsonl)).

No task exclusion and no patch to Django is needed. Pin the shared study virtual environment to CPython 3.12.11 (which satisfies Django's `requires-python = ">= 3.12"` and the frozen protocol's Python 3.12+ requirement) before running the trial matrix:

```sh
uv venv --python 3.12.11 /path/to/django-venv
uv pip install --python /path/to/django-venv/bin/python asgiref==3.13.0 sqlparse==0.6.1 tzdata==2026.6
/path/to/django-venv/bin/python -B docs/evidence/interface-change-preflight/check_bases.py /path/to/django
```

## Unmetered five-arm rehearsal

The 2 December 2026 amendment to the [frozen protocol](../interface-change-prereg/README.md#amendments) records the branch-specific Check 1 rule before any agent trial. [`benchmarks/coordination/django_grader.py`](../../../benchmarks/coordination/django_grader.py) implements Checks 1 through 3 under that amendment (isolated helper check on Task A alone, combined helper and consumer check on the merged tree, STALE oracle with helper-reuse counting and Django's target test suite).

[`benchmarks/coordination/test_django_fixture.py`](../../../benchmarks/coordination/test_django_fixture.py) runs an offline, zero-model rehearsal covering all five comparison arms (`worktrees`, `broadcast`, `langspan`, `sequential` and `single_agent`) and all three breaking-change mechanisms (`rename`, `signature` and `rettype`). It verifies isolated-A Check 1, `change_not_made` rejection of unchanged bases and forbidden compatibility shims, blind stale-consumer silent interference, inline re-implementation rejection (`call_count == 0`), real `git diff` broadcast extraction (at most 240 UTF-8 bytes), real `sequential` commit handoff, linked `langspan` worktrees and combined positive controls. To extend the same rehearsal to local pinned STALE-bench and Django clones with the CPython 3.12.11 environment, set `LANGSPAN_PREFLIGHT_DJANGO_GIT`, `LANGSPAN_PREFLIGHT_STALE_GIT` and `LANGSPAN_PREFLIGHT_PYTHON` when running `test_django_fixture.py`. No paid model trials have run.

## Turnkey runner for the approved study

[`benchmarks/coordination/django_experiment.py`](../../../benchmarks/coordination/django_experiment.py) implements the full 36-task, five-arm study protocol with cyclic `(k + a) mod 5` arm rotation, resumable append-only `attempts.jsonl` persistence, a single budgeted repair attempt, hard per-trial (`6,000,000` tokens or `$15.00`), per-condition (`75,000,000` tokens or `$180.00`), full-experiment (`350,000,000` tokens or `$850.00`) and consecutive-failure stopping rules, and statistical summarization (`summarize`).

Before running live trials, build the release binary from the committed `trunk` revision, prepare the CPython `3.12.11` virtual environment described earlier, and run `django_experiment.py run` with the dedicated benchmark Claude sign-in directory:

```sh
cargo build --release --locked
LANGSPAN_BENCH_CLAUDE_CONFIG_DIR=/path/to/claude-bench-config \
python3 -I -B benchmarks/coordination/django_experiment.py run \
  --upstream /path/to/STALE-bench \
  --django /path/to/django \
  --python /path/to/django-venv/bin/python \
  --langspan target/release/langspan \
  --agent claude \
  --model claude-opus-5-5 \
  --out-dir /path/to/runs/967-django
```

Before launching the first live trial, the runner checks that the [frozen protocol](../interface-change-prereg/README.md) is committed without local edits, verifies CPython `3.12.11` and the three Django test dependencies, checks the unmodified Django base suites, and records `prereg_commit`, `runner_commit`, `python_version`, `agent_cli_version` and `langspan_binary_sha256` in `manifest.json`. To resume after a pause, rerun the same command with the same `--out-dir`; completed `(task_id, arm)` pairs in `attempts.jsonl` are skipped while cumulative budget ceilings carry over.

The runner checks stored trial provenance before resuming. It rejects a changed model, runner, binary, environment version or budget. Each trial directory contains one `attempts.jsonl` row per initial or repair attempt. The top-level ledger contains the corresponding trial records. After a recorded infrastructure or quota pause, correct the external fault and pass `--resume-after-outage` with the original arguments. Use a separate directory for stand-in rehearsals.

To generate `summary.json` and `summary.md` (Wilson 95% intervals, exact two-sided McNemar tests with Holm-Bonferroni adjustment, Wilcoxon signed-rank tests with seeded bootstrap 95% intervals, cost per accepted task and the pre-registered decision rule), run:

```sh
python3 -I -B benchmarks/coordination/django_experiment.py summarize \
  --out-dir /path/to/runs/967-django --format markdown
```

Zero paid model trials have run yet. [`benchmarks/coordination/test_django_experiment.py`](../../../benchmarks/coordination/test_django_experiment.py) verifies the schedule, five-arm stand-in execution, repair attempts, resumability, every stopping rule and statistical reporting offline at `$0` API spend.
