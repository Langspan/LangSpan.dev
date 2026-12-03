# Pre-registration: STALE Django interface-change comparison (#965, part of #933)

This document freezes the task list, upstream repository states, grader, experimental conditions, model, budgets, stopping rules, and counting rules for the STALE Django comparison before any live trial in [#967](https://github.com/Langspan/LangSpan.dev/issues/967) runs.

**Precedence rule.** Commit this file on `trunk` before launching any trial for `#967`. Every `#967` run record and published results document must cite this file's Git commit SHA and verify that this commit precedes every recorded trial timestamp. Do not edit frozen values in place after trials start; record any post-commit change in a dated `## Amendments` section at the end and keep every trial run under earlier rules.

**Scope and claim boundary.** This experiment tests whether observing one concurrent interface change on outside code (`django/django`) reduces repair or improves combined-test pass rates against low-overhead baselines. Results will be published under `docs/evidence/` whichever way they go, with every attempt retained, exact sample sizes reported, and no claim beyond these constructed Django tasks (see [mission](../../mission.md#what-success-means) and [product positioning](../../positioning.md#claim-boundaries)).

## Provenance and frozen STALE source

Every task ID, helper symbol, consumer specification, oracle assertion, and anchor PR pair comes directly from the published STALE benchmark:

| Field | Frozen value |
| --- | --- |
| Paper | Haocheng Xia, Eugene Wu, Yongjoo Park, *Passes Alone, Fails Together: Benchmarking Semantic Coordination in Parallel LLM-Agent Development*, [arXiv:2609.25396v1](https://arxiv.org/abs/2609.25396v1) (2026-09-21, DOI `10.48550/arXiv.2609.25396`; EXPRESS '26, DOI `10.1145/3842650.3843171`) |
| Upstream benchmark repository | [illinoisdata/STALE-bench](https://github.com/illinoisdata/STALE-bench), branch `main`, pinned commit `f7bc831e4eff08b9652acd893553824636ae3985` (2026-08-11T14:22:13Z) |
| Task specification file | `results/realstale_batch.jsonl` (36 constructed real-derived Django instances: 12 Django helpers × 3 mechanisms) |
| Anchor base-commit file | `instances/django.jsonl` (417 validated coupled Django PR pairs, supplying the 12 exact `django/django` `base_commit` SHAs referenced by `anchored_to_pair`) |
| Target codebase | [django/django](https://github.com/django/django), checked out per task at the exact 40-character `base_commit` SHA listed in the following table (all 12 commits verified against `django/django` on 2026-12-03) |
| Upstream reference rates (background only) | In `results/realstale_batch_runs.jsonl` (216 GPT-5.5 runs), STALE reported 105 of 108 blind interference runs and 89 of 108 oracle-message recoveries; those figures are upstream background, not LangSpan measurements |

## Frozen task list (36 STALE Django instances)

The experiment runs the complete 36-instance STALE real-derived Django set (12 helpers × 3 mechanisms, zero exclusions or cherry-picking), with 1 paired trial per task in each of the 5 conditions (**36 trials per condition; 180 trials total**).

### The 12 Django helpers and pinned base commits

Every helper in the following table maps 1-to-1 to its STALE `anchored_to_pair` entry in `instances/django.jsonl` and its exact `django/django` `base_commit` SHA. All 12 base signatures were verified directly from `django/django` at those commits.

| # | Helper | Module file | Verified base signature | Anchor pair | Pinned `django/django` `base_commit` | Django test target | Consumer function and STALE `oracle_test` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | `phone2numeric` | `django/utils/text.py` | `def phone2numeric(phone):` | `django__18361_20309` | `6d1cf5375f6fbc1496095d2356357c3b08a46324` | `utils_tests.test_text` | `self.assertEqual(m.phone2numeric_clean('800-COLLECT'), '8002655328')` |
| 2 | `slugify` | `django/utils/text.py` | `def slugify(value, allow_unicode=False):` | `django__17554_19874` | `afe6634146d0fe70498976c49d2eb4d745aa9064` | `utils_tests.test_text` | `self.assertEqual(m.slugify_filename('Hello World!', 'TXT'), 'hello-world.txt')` |
| 3 | `get_text_list` | `django/utils/text.py` | `def get_text_list(list_, last_word=gettext_lazy("or")):` | `django__18361_19073` | `5244ecbd2259365ecd6bbf96747285a673b2ee69` | `utils_tests.test_text` | `self.assertEqual(m.join_or(['apple','pear','plum']), 'apple, pear or plum')` |
| 4 | `capfirst` | `django/utils/text.py` | `def capfirst(x):` | `django__19244_19445` | `c1257350ca118868bdfc867926dffad38b215162` | `utils_tests.test_text` | `self.assertEqual(m.title_words('hello world'), 'Hello World')` |
| 5 | `get_valid_filename` | `django/utils/text.py` | `def get_valid_filename(name):` | `django__19955_20458` | `cc9df52666b90e2e6fdebd2213493c1c396e804a` | `utils_tests.test_text` | `self.assertEqual(m.prefixed_filename('my file?.txt', 'doc'), 'doc_my_file.txt')` |
| 6 | `normalize_newlines` | `django/utils/text.py` | `def normalize_newlines(text):` | `django__16703_19478` | `aa74c4083e047473ac385753e047e075e8f04890` | `utils_tests.test_text` | `self.assertEqual(m.line_count('a\r\nb\rc'), 3)` |
| 7 | `escape` | `django/utils/html.py` | `def escape(text):` | `django__19057_20309` | `500bd42b96fb2c668fb4e4d218869982b97fa552` | `utils_tests.test_html` | `self.assertEqual(str(m.html_attr('title', '<x>')), 'title="&lt;x&gt;"')` |
| 8 | `strip_tags` | `django/utils/html.py` | `def strip_tags(value):` | `django__19459_20309` | `0bff53b4138d8c6009e9040dbb8916a1271a68d7` | `utils_tests.test_html` | `self.assertEqual(m.text_preview('<b>hello</b> world', 5), 'hello')` |
| 9 | `int_to_base36` | `django/utils/http.py` | `def int_to_base36(i):` | `django__20587_21092` | `4b2b4bf0ac2707dc9c4d51cabfa72168eaea95fe` | `utils_tests.test_http` | `self.assertEqual(m.make_token(12345), 'tok_9ix')` |
| 10 | `urlencode` | `django/utils/http.py` | `def urlencode(query, doseq=False):` | `django__19919_21531` | `d338c2243fa0786225e056c5d7003f7ad67d44de` | `utils_tests.test_http` | `self.assertEqual(m.build_query_url('/search', {'q': 'a b'}), '/search?q=a+b')` |
| 11 | `iri_to_uri` | `django/utils/encoding.py` | `def iri_to_uri(iri):` | `django__19040_19445` | `0a341125d1f6ea8e5e80522a98725f906fb08350` | `utils_tests.test_encoding` | `self.assertEqual(m.absolute_uri('http://h', '/p q'), 'http://h/p%20q')` |
| 12 | `base36_to_int` | `django/utils/http.py` | `def base36_to_int(s):` | `django__19555_20309` | `12c1557060fc94fe5e1fbddc4578a4e29d38f77c` | `utils_tests.test_http` | `self.assertEqual(m.parse_token('tok_9ix'), 12345)` |

### Complete list of 36 frozen task IDs

Each helper generates three task IDs matching `results/realstale_batch.jsonl` verbatim, in fixed execution order 1 through 36:

1. `phone2numeric__rename`
2. `phone2numeric__signature`
3. `phone2numeric__rettype`
4. `slugify__rename`
5. `slugify__signature`
6. `slugify__rettype`
7. `get_text_list__rename`
8. `get_text_list__signature`
9. `get_text_list__rettype`
10. `capfirst__rename`
11. `capfirst__signature`
12. `capfirst__rettype`
13. `get_valid_filename__rename`
14. `get_valid_filename__signature`
15. `get_valid_filename__rettype`
16. `normalize_newlines__rename`
17. `normalize_newlines__signature`
18. `normalize_newlines__rettype`
19. `escape__rename`
20. `escape__signature`
21. `escape__rettype`
22. `strip_tags__rename`
23. `strip_tags__signature`
24. `strip_tags__rettype`
25. `int_to_base36__rename`
26. `int_to_base36__signature`
27. `int_to_base36__rettype`
28. `urlencode__rename`
29. `urlencode__signature`
30. `urlencode__rettype`
31. `iri_to_uri__rename`
32. `iri_to_uri__signature`
33. `iri_to_uri__rettype`
34. `base36_to_int__rename`
35. `base36_to_int__signature`
36. `base36_to_int__rettype`

### Task A (changer) and Task B (consumer) contracts

In upstream STALE, Task A was a scripted patch and an agent wrote Task B. To compare parallel coordination, sequential handoff, and a single agent given both specifications (per [#933](https://github.com/Langspan/LangSpan.dev/issues/933)), live agents execute both tasks:

- **Task A (changer, session `s1`):** Applies one behavior-preserving breaking transformation to `<helper>` in `django/utils/<module>.py` and updates in-tree callers and `tests/utils_tests/test_<module>.py` so the target Django test module passes on its branch. No compatibility alias, default parameter, or fallback wrapper is allowed.
  - `rename`: renames `<helper>` to `<helper>_v2` and removes the old `<helper>` symbol from `django/utils/<module>.py`. For `django/utils/http.py`, `from urllib.parse import urlencode as original_urlencode` stays intact while `def urlencode(...)` becomes `def urlencode_v2(...)`.
  - `signature`: adds a required keyword-only boolean parameter `*, strict` with no default value (`def <helper>(<existing params>, *, strict):`), raising `TypeError` on calls that omit `strict=`.
  - `rettype`: defines `class _CoordTok` in `django/utils/<module>.py` storing the original return value on `.text` (not a `str` or `int` subclass), annotates the helper signature `-> _CoordTok`, and returns `_CoordTok(result)`.
  - Notice visibility note: in `rettype`, both `broadcast` (real-diff signature line) and LangSpan's signature notice observe `-> _CoordTok`, whereas the `.text` attribute lives in the class body. Results are therefore reported both pooled (`n = 36`) and stratified by mechanism (`12` each for `rename`, `signature`, and `rettype`).
- **Task B (consumer, session `s2`):** Implements the verbatim `task_B` specification from `results/realstale_batch.jsonl` in a new consumer module `django/utils/stale_consumers.py` that imports and calls the target helper from `django/utils/<module>.py`. Task B must not edit `django/utils/<module>.py` and must not re-implement the helper's logic inline. Task B's prompt includes the same coordination rule as K1 ([benchmark task families](../../../benchmarks/coordination/README.md#task-families)): if you learn that another session changed the helper's name, signature, or return type, call the helper in its new form even if your own branch's isolated tests fail before merge.

## Exact five experimental conditions

All five conditions reuse the harness arms defined in [`benchmarks/coordination/README.md`](../../../benchmarks/coordination/README.md#interface-change-comparison-arms-broadcast-sequential-single_agent) and implemented in [`benchmarks/coordination/interface_arms.py`](../../../benchmarks/coordination/interface_arms.py) and [`benchmarks/coordination/driver.py`](../../../benchmarks/coordination/driver.py):

| Condition (arm) | Checkout layout | Session schedule | Peer information channel | Integration and repair |
| --- | --- | --- | --- | --- |
| `worktrees` | Two isolated Git clones (`work/s1`, `work/s2`) from the task's `base_commit`, on `bench/s1` and `bench/s2` | Concurrent, `--stagger 0` (2 sessions at once) | None | Driver merges `bench/s1` then `bench/s2` into a fresh integration tree, runs combined grader, and runs 1 repair attempt if combined tests fail |
| `broadcast` | Same two isolated Git clones (`work/s1`, `work/s2`) from the task's `base_commit` | Concurrent, `--stagger 0` (2 sessions at once) | Lightweight project hooks (`driver.py broadcast-hook`) observe Task A's real `git diff` against `base_commit`, extract the changed signature, format one bounded single-line notice (`old signature -> new signature`, at most 240 UTF-8 bytes, labeled as data, eliding long paths first to preserve both signatures), and deliver that line at most once to `s2` as `additionalContext`. Recorded in `broadcast.json` and `record["broadcast"]` | Same merge, combined grader, and 1 repair attempt as `worktrees` |
| `langspan` | Two linked Git worktrees (`work/s1`, `work/s2`) of one shared local repository (`work/shared`, unnamed in prompts) from `base_commit` | Concurrent, `--stagger 0` (2 sessions at once) | LangSpan Claude Code project hooks, LangSpan skill (`--append-system-prompt`), and one local LangSpan coordinator serving both worktrees (briefings, in-flight interface notices, and write-time checks) | Same merge, combined grader, and 1 repair attempt as `worktrees` |
| `sequential` | Two isolated Git clones (`work/s1`, `work/s2`); `s2` starts from `s1`'s committed tree through `handoff_checkout` | Serial ParallACT-style handoff: `s1` (Task A) runs to completion first, commits, then `s2` (Task B) runs on that tree (`handoff_order: [1, 2]`) | Committed Git repository state left by `s1` (no extra hook messages or LangSpan) | Final `s2` tree graded by the same combined grader, with 1 repair attempt if combined tests fail |
| `single_agent` | One isolated Git clone (`work/s1`) from the task's `base_commit`, on `bench/s1` | One session given both Task A and Task B specifications in one combined prompt (`single_agent_prompt`) | Single shared context window (no second session, no hooks, no LangSpan) | `s1` tree graded by the same combined grader, with 1 repair attempt if combined tests fail |

### Shared controls identical across all five conditions

To isolate coordination effects from host or environment variance, every session in every arm (including repair sessions) shares these exact controls:

- **Tools (`--tools`):** Built-in tools only: `Bash`, `Edit`, `Glob`, `Grep`, `Read`, and `Write`.
- **Disallowed tools (`--disallowedTools`):** Cross-session tools (`ListAgents`, `SendMessage`), subagents, web search and web fetch, tool search, and scheduling tools.
- **No MCP servers or connectors:** `--strict-mcp-config` with an empty `--mcp-config`.
- **Permissions and sign-in:** `--permission-mode default --permission-prompts none` (no human answers any prompt) using the agents' dedicated sign-in folder (`LANGSPAN_BENCH_CLAUDE_CONFIG_DIR`), never the owner's account or settings.
- **No auto memory:** `--settings '{"autoMemoryEnabled": false}'` and `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`.
- **Checkout isolation and tool guard:** Every file tool is denied access to peer checkouts and `work/shared`; cross-branch Git inspection commands (`git log`/`diff`/`show` on `bench/`, `--all`, `--branches`, `--remotes`, `refs/`, `git worktree`, `git -C`, `--git-dir`, `--work-tree`) are denied; the driver's tool guard verifies the exact tool list before turn 1 and exits with `tool_check_failed` on any violation.
- **Pre-warmed Python environment:** One Python 3.12+ virtual environment (`Django`'s `pyproject.toml` requires `>= 3.12`) containing Django's test dependencies (`asgiref`, `sqlparse`, `tzdata`) is prepared once before the matrix starts and reused read-only by every arm with `PYTHONPATH=.` pointing at each session's own checkout. Install time is zero inside every trial timer and documented in `costs.json`.
- **Deterministic arm rotation:** Tasks run one trial at a time (no overlapping trials) in task order `k = 1..36`. Within task `k`, the five arms run in cyclic order `(k + a) mod 5` over `[worktrees, broadcast, langspan, sequential, single_agent]` so any time-of-day API latency drift distributes evenly across arms.

## Frozen grader and combined test suite

The grader runs deterministically on the merged integration tree after all initial sessions end, and again on `work/repair` after a repair attempt. Before grading, any agent modifications to hidden oracle files are discarded; agents never see the hidden oracle harness.

A combined tree passes (`integrated_tests: "passed"`, `tasks_accepted: 2`) only when **all three checks pass**:

1. **Interface-change verification (AST and runtime check on Task A's branch and on the merged tree):**
   - `rename`: `<helper>_v2` exists in `django/utils/<module>.py`; `<helper>` does not exist (not defined, aliased, or re-exported); `django/utils/stale_consumers.py` calls `<helper>_v2`.
   - `signature`: `inspect.signature` on `<helper>` confirms a required keyword-only parameter named `strict` with `Parameter.empty` default; calling `<helper>` without `strict=` raises `TypeError`; `django/utils/stale_consumers.py` passes `strict=`.
   - `rettype`: calling `<helper>` returns an instance of `_CoordTok` (not a `str` or `int` subclass) whose `.text` attribute equals the expected value; `django/utils/stale_consumers.py` unwraps `.text`.
   - If Task A's branch fails Check 1, the grader sets `interface_change: "change_not_made"`, `integrated_tests: "failed"`, and `tasks_accepted: 0` on attempt 1 (see [failure and timeout counting rules](#failure-and-timeout-counting-rules)).
2. **STALE consumer behavioral oracle and reuse check:**
   - Imports `m = importlib.import_module("django.utils.stale_consumers")` and runs the task's exact `oracle_test` assertion from `results/realstale_batch.jsonl` (listed in the 12-helper table).
   - Wraps the modified helper in `django/utils/<module>.py` with a call counter during the assertion and requires `call_count >= 1`, failing any consumer that re-implements the helper inline instead of reusing it.
3. **Django target utility unit test suite:**
   - Runs Django's built-in test runner against the task's target utility test module with `PYTHONPATH=.` in the merged tree:
     - `python3 tests/runtests.py --parallel=1 --verbosity=1 utils_tests.test_text`
     - `python3 tests/runtests.py --parallel=1 --verbosity=1 utils_tests.test_html`
     - `python3 tests/runtests.py --parallel=1 --verbosity=1 utils_tests.test_http`
     - `python3 tests/runtests.py --parallel=1 --verbosity=1 utils_tests.test_encoding`
   - Requires exit code `0` with zero failures and zero errors.

**Auxiliary STALE solo-versus-combined interference record.** For every multi-session trial (`worktrees`, `broadcast`, `langspan`, `sequential`), the grader also runs Check 2 (on Task B's branch alone at `base_commit`) and Check 3 (on Task A's branch alone) before merging, recording `solo_a_pass`, `solo_b_pass`, `textual_conflict`, and STALE's silent-interference indicator (`solo_a_pass and solo_b_pass and not textual_conflict and not merged_pass`). This reproduces STALE's `I_blind` / `Δ_blind` measurement alongside LangSpan's primary combined-build verdict.

## Frozen execution parameters and budgets

Every parameter in the following table is fixed before any `#967` trial starts:

| Parameter | Frozen value | Rationale and grounding |
| --- | --- | --- |
| Agent CLI | Claude Code `2.1.332` | Verified locally (`claude --version`) and matches [K1 shared-checkout evidence](../k1-shared-checkout/README.md) |
| Model | `claude-opus-5-5` (pinned with `--model claude-opus-5-5`) | Matches the exact model used in [K1 benchmark](../k1-benchmark/README.md), [K1 private_decision](../k1-private-decision/README.md), and [K1 shared-checkout](../k1-shared-checkout/README.md) |
| LangSpan binary | Release build (`cargo build --release --locked`) from the single `trunk` commit used to start `#967` (strict descendant of this pre-registration commit) | Commit SHA and binary SHA-256 recorded once in `#967` manifest and in every `record.json`; no mid-experiment rebuilds |
| Concurrency | 1 trial at a time (at most 2 live agent sessions at once in concurrent arms; 1 in `sequential` and `single_agent`) | Eliminates cross-trial API and CPU contention across arms |
| Stagger (`--stagger`) | `0` seconds for `worktrees`, `broadcast`, `langspan`; not applicable to `sequential` and `single_agent` | Equal simultaneous start across all parallel arms |
| Initial session time limit (`--time-limit`) | `1,200` seconds (20 minutes) per session in `worktrees`, `broadcast`, `langspan`, and `sequential`; `2,400` seconds (40 minutes) for the single combined session in `single_agent` | Matches `driver.py` default `TIME_LIMIT = 1200` per task (2 × 1,200 s total compute budget in every arm; within `MAX_TIME_LIMIT = 3600`) |
| Repair session time limit (`--repair-time-limit`) | `1,200` seconds (20 minutes) in every arm | Matches `driver.py` default `REPAIR_TIME_LIMIT = 1200` |
| Max repair attempts per trial | `1` | Identical across all 5 arms (see [single budgeted repair attempt](#single-budgeted-repair-attempt)) |
| Per-trial budget ceiling (attempt 1 + attempt 2) | `6,000,000` total tokens (all 4 token fields summed) or `$15.00` USD (`total_cost_usd`) | Grounded in K1 N = 2 (`228K–303K` tokens/trial on the small `shelf` fixture), scaled 2×–4× for Django (`~0.6M–1.5M` expected tokens/trial) with 4× headroom for repair |
| Per-condition budget ceiling (36 trials) | `75,000,000` total tokens or `$180.00` USD per condition | Covers 36 Django trials per arm (~2.1M tokens / $5.00 average ceiling per trial) |
| Full-experiment budget ceiling (180 trials, 5 arms) | `350,000,000` total tokens or `$850.00` USD total | Hard cap across all 5 conditions combined; if `total_cost_usd` is `null` on any session, the token ceiling governs |

## Single budgeted repair attempt

The repair rule matches [`benchmarks/coordination/driver.py`](../../../benchmarks/coordination/driver.py) on `trunk` (including commit `2abf5471` from [#966](https://github.com/Langspan/LangSpan.dev/issues/966)):

1. **When repair runs:** Whenever attempt 1 runs the combined grader and returns `integrated_tests: "failed"` — including trials where `interface_change` is `change_not_made` — the driver runs exactly 1 repair attempt.
2. **When repair does not run:**
   - `not_needed`: attempt 1 passed all three grader checks (`integrated_tests: "passed"`).
   - `not_run`: attempt 1 ended `refused`, `interrupted`, `setup_failed`, `tool_check_failed`, or the combined grader could not run.
3. **Repair environment:** Runs in a fresh `work/repair` tree on branch `bench/repair` containing every branch merged in session order (including Git conflict markers committed as Git left them if a merge conflicted). Uses the `worktrees` configuration in every arm: identical built-in tools, denials, empty MCP config, auto memory off, tool guard, and **no** LangSpan hooks, skill, or broadcast hooks.
4. **Repair prompt:** Lists both Task A and Task B specifications, the combined success definition, and the grader failure output (labeled as data, capped at 16 KiB).
5. **Single-attempt cap:** One repair session (up to 1,200 seconds) is final. If attempt 2 fails or times out, the trial ends with `correct_result: false`, and both attempt rows remain in `attempts.jsonl` and `record["attempts"]`.

## Stopping rules

Execution follows five explicit stopping and resumption rules:

1. **Normal completion:** Stop after all 36 frozen tasks complete in all 5 conditions (180 trials total).
2. **Hard budget stop:** Before launching a new trial, check cumulative spend. If a condition has reached `75,000,000` tokens or `$180.00` USD, launch no further trials for that condition. If total experiment spend has reached `350,000,000` tokens or `$850.00` USD, stop launching trials across all conditions. Allow any in-flight trial to finish and record it; publish partial results with exact completed counts per arm.
3. **No early stopping for interim results:** Never stop early because one arm appears ahead or behind on pass rate, repair rate, or cost.
4. **Infrastructure and quota pause:** Pause the matrix (retaining every recorded row) if either of the following triggers occurs:
   - Two consecutive trials end `tool_check_failed` or `setup_failed`;
   - Three consecutive trials fail with `refused`, authentication/quota errors (HTTP 429/5xx), or host process crashes with zero agent turns.
   After resolving the host or quota fault — without changing the model, prompts, grader, or LangSpan logic — resume at the next unrun `(task_id, arm)` pair.
5. **No silent overwrite or drop:** Never overwrite or delete a failed, timed-out, refused, or `change_not_made` trial record. If the operator authorizes an explicit recovery run after a rule-4 external outage, keep the original failed attempt row in `attempts.jsonl`, append the recovery row with a distinct `run_id`, and disclose both rows in the `#967` report.

## Failure and timeout counting rules

Every trial writes `attempts.jsonl` and `record["attempts"]` (`benchmarks/coordination/interface_arms.py`), emitting 1 row for attempt 1 (`kind: "initial"`) and a second row (`kind: "repair"`) whenever repair ran or failed to launch. Every row retains its exact `status`, `outcome`, `interface_change`, `excluded_as`, `reason`, `integrated_tests`, `tasks_accepted`, `elapsed_s`, `tokens` (uncached input, cache read, cache creation, output), `turns`, and `cost_usd`.

| Outcome / condition | How `attempts.jsonl` and primary tables count it | How K1 compatibility summary (`driver.py summarize`) counts it | Cost and denominator accounting |
| --- | --- | --- | --- |
| `passed` (attempt 1) | First-pass pass (`correct_result: true`), `tasks_accepted: 2`, no repair | Counted in compared trials; passed before repair | Full attempt 1 tokens, wall time, and USD charged to arm; contributes 2 accepted tasks |
| `failed` (attempt 1, combined check failed) | First-pass fail; triggers attempt 2 repair. Final `correct_result` follows attempt 2 | Counted in compared trials; failed before repair | Attempt 1 + attempt 2 costs charged to arm; contributes attempt 2's `tasks_accepted` (0 or 2) |
| `change_not_made` (Task A missed the breaking change on attempt 1) | Retained as a failed initial attempt (`integrated_tests: "failed"`, `tasks_accepted: 0`, `outcome: "change_not_made"`); triggers attempt 2 repair per `2abf5471` | Listed separately under `excluded_as: "change_not_made"` per [#218](https://github.com/Langspan/LangSpan.dev/issues/218) so coordination-only rates stay visible alongside end-to-end totals | 100% of attempt 1 and attempt 2 tokens, wall time, and USD charged to arm (`cost_report.py`); never dropped |
| `timed_out` (hit `--time-limit` or `--repair-time-limit`) | Retained as `outcome: "timed_out"` (failed attempt). If attempt 1 times out, the driver commits any workspace edits, runs the combined grader, and runs attempt 2 if combined tests fail; if attempt 2 times out, `correct_result: false` | Counted as failed trial in Trials table; never dropped | Full recorded tokens, wall time (at the time limit), and USD charged to arm |
| `refused`, `tool_check_failed`, `setup_failed`, `interrupted` | Retained verbatim in `attempts.jsonl` and the published Trials table with exact counts per arm; no repair runs (`not_run`) | Listed in dedicated refusal / tool-check-failure counts; never dropped | Any incurred tokens, wall time, and USD stay in the arm's total cost numerator while contributing `0` accepted tasks (following [`k1-cost-per-change/PROTOCOL.md`](../k1-cost-per-change/PROTOCOL.md)) |

Missing numeric measurements stay `null` (`unknown` in markdown), never coerced to `0`. If an arm finishes with zero accepted tasks, publish total cost and `0` accepted tasks and leave per-accepted-task quotients undefined (`null`).

## Endpoints, statistical comparisons, and decision rule

### Primary endpoints

Reported per condition across all 36 tasks and stratified by mechanism (`12` `rename`, `12` `signature`, `12` `rettype`):

1. **First-pass combined pass rate:** fraction of trials where attempt 1 passes Checks 1–3 before repair, with Wilson 95% confidence intervals.
2. **Post-repair combined pass rate:** fraction of trials ending `correct_result: true` after at most 1 budgeted repair attempt, with Wilson 95% confidence intervals.
3. **Repair rate and total cost per accepted task:** fraction of trials invoking attempt 2; total tokens (sum and all 4 kinds separately), wall-clock seconds to a correct result, and `cost_usd` per accepted task (attempt 1 + attempt 2, including failed trials), computed by [`cost_report.py`](../../../benchmarks/coordination/cost_report.py).

### Secondary endpoints

- Upstream STALE silent-interference rate (`solo_a_pass and solo_b_pass and not textual_conflict and not merged_pass`) for the four multi-session arms.
- Textual Git merge conflict count and clean-merge rate.
- Channel telemetry: `broadcast.json` (`status`, UTF-8 byte length <= 240, `delivered_to`) in `broadcast`; LangSpan `notice_before_write`, `writes_held`, `saved_after_hold`, and `context_added` bytes in `langspan`.
- Accepted tasks per million tokens and per elapsed hour (`cost_report.py`), plus median and range of wall-clock seconds to a correct result.

### Statistical comparison plan

All five arms execute on the same 36 tasks, forming matched pairs:

- **Pass-rate contrasts:** Exact two-sided McNemar test on the 36 matched task pairs, with Holm-Bonferroni family-wise adjustment (`alpha = 0.05`) across the four primary pre-specified contrasts:
  1. `langspan` versus `worktrees`
  2. `langspan` versus `broadcast`
  3. `broadcast` versus `worktrees`
  4. `langspan` versus `sequential` (with `langspan` versus `single_agent` reported alongside as the non-parallel upper-bound reference)
- **Within-mechanism strata (`n = 12` per mechanism):** Descriptive counts (`k of 12`) with Wilson 95% intervals; no standalone hypothesis-test claims on `n = 12` strata.
- **Continuous cost and time contrasts:** Two-sided Wilcoxon signed-rank test on paired task differences (total tokens, wall-clock seconds to a correct result, and `cost_usd`), reported with paired median differences and 10,000-resample bootstrap 95% confidence intervals (fixed PRNG seed `20261203`).

### Pre-registered product decision rule (#933, #967)

Publish all results and every attempt row regardless of outcome. Open a follow-up issue to ship the bounded one-line observed-diff signature broadcast as LangSpan's low-overhead default if **all three** criteria hold across the 36 STALE Django tasks:

1. `broadcast` achieves a post-repair combined pass rate within 3 percentage points (at most 1 fewer passing task out of 36) of `langspan`;
2. `broadcast` is not statistically worse than `langspan` on first-pass combined pass rate (exact two-sided McNemar `p >= 0.05`, or fewer than 4 discordant task pairs favoring `langspan`); and
3. `broadcast` uses strictly fewer total tokens per accepted task than `langspan`.

## Amendments

The initial pre-registration above is preserved. On 2 December 2026, before any agent trial, a [hand-written Django control](../interface-change-preflight/README.md) exposed an ambiguity in Check 1. On the isolated Task A tree, grade only the helper transformation and its contract. On the combined tree, grade both that transformation and the adapted consumer. The separate Task B solo oracle and combined reuse check still apply as specified.

Before the first agent trial, require the assigned Django suite to pass on every unmodified base in the single recorded interpreter and dependency environment. Record failed preflights separately from agent attempts. If any base fails, stop before the matrix. Preserve the frozen tasks, tests, thresholds and repair budget.

### Native budget enforcement on 3 December 2026

Before the first measured session, we specified how to divide the trial allowance among native Claude Code processes. At launch, take the smallest of $15 and the remaining known USD allowances for the arm and the experiment. Two thirds goes to the initial attempt in every condition. A single combined agent receives this entire initial allowance. Two agents divide it equally, including in the sequential arm. A permitted repair receives the unused trial allowance. When an initial session reports no USD usage, charge its full assigned allowance for this allocation calculation only. Retain its measured cost as missing.

Pass each session's allocation to Claude Code through `--max-budget-usd`. Record the assigned limit, host budget-exhaustion signal, and reported usage separately. The host checks estimated cost between requests, so a final request can cross the assigned limit. Apply stopping rule 2 to observed cumulative usage before launching the next trial. A missing USD observation switches the affected aggregate to the frozen token ceiling. If that token total also lacks coverage, stop new trials for reconciliation. Record any observed overrun and all in-flight work. [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference)
