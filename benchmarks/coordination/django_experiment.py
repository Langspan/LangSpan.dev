#!/usr/bin/env python3
"""Executable, resumable, budget-guarded STALE Django experiment runner (#967).

Implements the frozen protocol in ``docs/evidence/interface-change-prereg/README.md``
and its 2 December 2026 Check 1 amendment:

- ``run`` executes the 36 frozen STALE Django tasks across the 5 experimental
  conditions (``worktrees``, ``broadcast``, ``langspan``, ``sequential``,
  ``single_agent``) in cyclic arm order ``(k + a) mod 5``, one trial at a time,
  enforcing all frozen controls, the single budgeted repair attempt, resumable
  append-only ``attempts.jsonl`` persistence, and hard budget/failure stopping
  rules.
- ``summarize`` reads ``attempts.jsonl``, computes per-arm primary and secondary
  endpoints (pooled and stratified by mechanism), paired exact McNemar tests
  with Holm-Bonferroni adjustment, paired Wilcoxon signed-rank tests with
  seeded bootstrap 95% confidence intervals, and evaluates the pre-registered
  product decision rule.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import json
import math
import os
from pathlib import Path
import random
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parents[1]
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import django_fixture  # noqa: E402
import django_grader  # noqa: E402
import driver  # noqa: E402
import interface_arms  # noqa: E402
import runner  # noqa: E402

EXPECTED_CLAUDE_VERSION = "2.1.332"
SCHEMA_VERSION = 1
PREREG_RELPATH = Path("docs/evidence/interface-change-prereg/README.md")
PREREG_PATH = REPO_ROOT / PREREG_RELPATH
STALE_PIN = django_fixture.PIN
ARMS = django_fixture.ARMS  # ("worktrees", "broadcast", "langspan", "sequential", "single_agent")
MECHANISMS = ("rename", "signature", "rettype")
TOKEN_ORDER = ("input", "cache_read", "cache_creation", "output")

# Frozen execution parameters from docs/evidence/interface-change-prereg/README.md.
EXPECTED_PYTHON_VERSION = "3.12.11"
DEFAULT_MODEL = "claude-opus-5-5"
DEFAULT_TIME_LIMIT_S = 1200
DEFAULT_SINGLE_AGENT_TIME_LIMIT_S = 2400
DEFAULT_REPAIR_TIME_LIMIT_S = 1200
PER_TRIAL_TOKEN_CAP = 6_000_000
PER_TRIAL_USD_CAP = 15.0
PER_CONDITION_TOKEN_CAP = 75_000_000
PER_CONDITION_USD_CAP = 180.0
TOTAL_TOKEN_CAP = 350_000_000
TOTAL_USD_CAP = 850.0
MAX_CONSECUTIVE_INFRA_FAILURES = 2
MAX_CONSECUTIVE_AUTH_FAILURES = 3

# Statistical constants from docs/evidence/interface-change-prereg/README.md.
Z95 = 1.959963984540054
BOOTSTRAP_RESAMPLES = 10_000
BOOTSTRAP_SEED = 20261203
PRIMARY_CONTRASTS = (
    ("langspan", "worktrees"),
    ("langspan", "broadcast"),
    ("broadcast", "worktrees"),
    ("langspan", "sequential"),
)
REFERENCE_CONTRASTS = (
    ("langspan", "single_agent"),
)

# Exit codes.
EXIT_OK = 0
EXIT_PREFLIGHT = 2
EXIT_BUDGET_STOP = 3
EXIT_INFRA_STOP = 4
EXIT_AUTH_STOP = 5

# Frozen 12 Django helpers in exact preregistration order (tasks 1..36).
FROZEN_HELPERS = (
    {
        "helper": "phone2numeric",
        "symbol": "django.utils.text.phone2numeric",
        "module_file": "django/utils/text.py",
        "anchor_pair": "django__18361_20309",
        "base_commit": "6d1cf5375f6fbc1496095d2356357c3b08a46324",
        "target": "utils_tests.test_text",
        "oracle_test": "self.assertEqual(m.phone2numeric_clean('800-COLLECT'), '8002655328')",
    },
    {
        "helper": "slugify",
        "symbol": "django.utils.text.slugify",
        "module_file": "django/utils/text.py",
        "anchor_pair": "django__17554_19874",
        "base_commit": "afe6634146d0fe70498976c49d2eb4d745aa9064",
        "target": "utils_tests.test_text",
        "oracle_test": "self.assertEqual(m.slugify_filename('Hello World!', 'TXT'), 'hello-world.txt')",
    },
    {
        "helper": "get_text_list",
        "symbol": "django.utils.text.get_text_list",
        "module_file": "django/utils/text.py",
        "anchor_pair": "django__18361_19073",
        "base_commit": "5244ecbd2259365ecd6bbf96747285a673b2ee69",
        "target": "utils_tests.test_text",
        "oracle_test": "self.assertEqual(m.join_or(['apple','pear','plum']), 'apple, pear or plum')",
    },
    {
        "helper": "capfirst",
        "symbol": "django.utils.text.capfirst",
        "module_file": "django/utils/text.py",
        "anchor_pair": "django__19244_19445",
        "base_commit": "c1257350ca118868bdfc867926dffad38b215162",
        "target": "utils_tests.test_text",
        "oracle_test": "self.assertEqual(m.title_words('hello world'), 'Hello World')",
    },
    {
        "helper": "get_valid_filename",
        "symbol": "django.utils.text.get_valid_filename",
        "module_file": "django/utils/text.py",
        "anchor_pair": "django__19955_20458",
        "base_commit": "cc9df52666b90e2e6fdebd2213493c1c396e804a",
        "target": "utils_tests.test_text",
        "oracle_test": "self.assertEqual(m.prefixed_filename('my file?.txt', 'doc'), 'doc_my_file.txt')",
    },
    {
        "helper": "normalize_newlines",
        "symbol": "django.utils.text.normalize_newlines",
        "module_file": "django/utils/text.py",
        "anchor_pair": "django__16703_19478",
        "base_commit": "aa74c4083e047473ac385753e047e075e8f04890",
        "target": "utils_tests.test_text",
        "oracle_test": "self.assertEqual(m.line_count('a\\r\\nb\\rc'), 3)",
    },
    {
        "helper": "escape",
        "symbol": "django.utils.html.escape",
        "module_file": "django/utils/html.py",
        "anchor_pair": "django__19057_20309",
        "base_commit": "500bd42b96fb2c668fb4e4d218869982b97fa552",
        "target": "utils_tests.test_html",
        "oracle_test": "self.assertEqual(str(m.html_attr('title', '<x>')), 'title=\"&lt;x&gt;\"')",
    },
    {
        "helper": "strip_tags",
        "symbol": "django.utils.html.strip_tags",
        "module_file": "django/utils/html.py",
        "anchor_pair": "django__19459_20309",
        "base_commit": "0bff53b4138d8c6009e9040dbb8916a1271a68d7",
        "target": "utils_tests.test_html",
        "oracle_test": "self.assertEqual(m.text_preview('<b>hello</b> world', 5), 'hello')",
    },
    {
        "helper": "int_to_base36",
        "symbol": "django.utils.http.int_to_base36",
        "module_file": "django/utils/http.py",
        "anchor_pair": "django__20587_21092",
        "base_commit": "4b2b4bf0ac2707dc9c4d51cabfa72168eaea95fe",
        "target": "utils_tests.test_http",
        "oracle_test": "self.assertEqual(m.make_token(12345), 'tok_9ix')",
    },
    {
        "helper": "urlencode",
        "symbol": "django.utils.http.urlencode",
        "module_file": "django/utils/http.py",
        "anchor_pair": "django__19919_21531",
        "base_commit": "d338c2243fa0786225e056c5d7003f7ad67d44de",
        "target": "utils_tests.test_http",
        "oracle_test": "self.assertEqual(m.build_query_url('/search', {'q': 'a b'}), '/search?q=a+b')",
    },
    {
        "helper": "iri_to_uri",
        "symbol": "django.utils.encoding.iri_to_uri",
        "module_file": "django/utils/encoding.py",
        "anchor_pair": "django__19040_19445",
        "base_commit": "0a341125d1f6ea8e5e80522a98725f906fb08350",
        "target": "utils_tests.test_encoding",
        "oracle_test": "self.assertEqual(m.absolute_uri('http://h', '/p q'), 'http://h/p%20q')",
    },
    {
        "helper": "base36_to_int",
        "symbol": "django.utils.http.base36_to_int",
        "module_file": "django/utils/http.py",
        "anchor_pair": "django__19555_20309",
        "base_commit": "12c1557060fc94fe5e1fbddc4578a4e29d38f77c",
        "target": "utils_tests.test_http",
        "oracle_test": "self.assertEqual(m.parse_token('tok_9ix'), 12345)",
    },
)

FROZEN_TASK_IDS = tuple(
    f"{item['helper']}__{mech}"
    for item in FROZEN_HELPERS
    for mech in MECHANISMS
)

STANDIN_MODES = (
    "pass",
    "stale_then_repair_pass",
    "stale_then_repair_fail",
    "change_not_made_then_repair_pass",
    "change_not_made_then_repair_fail",
    "setup_failed",
    "tool_check_failed",
    "refused",
    "auth_quota_error",
    "zero_turn_crash",
    "high_cost",
)

DJANGO_CLAUDE_TOOLS = (
    "Read(./**)",
    "Edit(./**)",
    "Write(./**)",
    "Glob",
    "Grep",
    "Bash(python3 tests/runtests.py:*)",
    "Bash(python3 -B tests/runtests.py:*)",
    "Bash(python3 -m unittest:*)",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git add:*)",
    "Bash(git commit:*)",
)

AUTH_QUOTA_PATTERN = re.compile(
    r"(?:\b429\b|\b50[0234]\b|\b529\b|rate[_ -]?limit|quota|overloaded|"
    r"authentication_error|invalid_api_key|unauthorized|permission_error)",
    re.IGNORECASE,
)


def utc_now():
    return datetime.now(timezone.utc).isoformat()


def _write_json_0600(path, payload):
    path = Path(path)
    fd, tmp_name = tempfile.mkstemp(prefix=".django-exp-", dir=str(path.parent))
    try:
        os.chmod(tmp_name, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(json.dumps(payload, indent=2) + "\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_name, path)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def _write_text_0600(path, text):
    path = Path(path)
    fd, tmp_name = tempfile.mkstemp(prefix=".django-exp-", dir=str(path.parent))
    try:
        os.chmod(tmp_name, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(text)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_name, path)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def append_attempt_jsonl(path, record):
    """Append one trial JSONL record to PATH with 0600 permissions, flushed and fsynced."""
    path = Path(path)
    line = (json.dumps(record, sort_keys=False) + "\n").encode("utf-8")
    fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
    try:
        os.chmod(path, 0o600)
        view = memoryview(line)
        written = 0
        while written < len(view):
            written += os.write(fd, view[written:])
        os.fsync(fd)
    finally:
        os.close(fd)


def load_attempts_jsonl(path):
    """Read all valid JSON objects from an append-only attempts.jsonl file."""
    path = Path(path)
    if not path.is_file():
        return []
    rows = []
    with path.open("r", encoding="utf-8") as handle:
        for lineno, raw in enumerate(handle, 1):
            raw = raw.strip()
            if not raw:
                continue
            try:
                obj = json.loads(raw)
            except ValueError as exc:
                raise ValueError(f"{path}:{lineno}: malformed JSONL record: {exc}") from exc
            if not isinstance(obj, dict):
                raise ValueError(f"{path}:{lineno}: expected JSON object")
            rows.append(obj)
    return rows


# --- Provenance & Environment Checks -----------------------------------------


def prereg_commit(repo_root=REPO_ROOT):
    """Return the verified Git commit SHA of the frozen preregistration document."""
    done = driver.git(
        "log", "-n", "1", "--format=%H", "--", str(PREREG_RELPATH),
        cwd=repo_root, check=False,
    )
    sha = done.stdout.strip()
    if done.returncode != 0 or not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise RuntimeError(
            f"cannot resolve committed Git SHA for {PREREG_RELPATH}; commit the pre-registration first"
        )
    return sha


def prereg_commit_timestamp(repo_root=REPO_ROOT):
    """Return the ISO 8601 committer timestamp of the frozen preregistration commit."""
    done = driver.git(
        "log", "-n", "1", "--format=%cI", "--", str(PREREG_RELPATH),
        cwd=repo_root, check=False,
    )
    return done.stdout.strip() if done.returncode == 0 and done.stdout.strip() else None


def prereg_is_dirty(repo_root=REPO_ROOT):
    """Return True if the frozen preregistration document has uncommitted changes."""
    done = driver.git(
        "status", "--porcelain", "--", str(PREREG_RELPATH),
        cwd=repo_root, check=False,
    )
    return bool(done.stdout.strip())


def parse_prereg_task_ids(prereg_path=PREREG_PATH):
    """Extract the ordered 36 frozen task IDs from the preregistration markdown."""
    text = Path(prereg_path).read_text(encoding="utf-8")
    return tuple(re.findall(r"^\d+\. `([a-z0-9_]+)`$", text, re.MULTILINE))


def python_version_of(python_exe):
    """Return the exact version string (e.g. '3.12.11') of PYTHON_EXE."""
    done = subprocess.run(
        [str(python_exe), "-I", "-B", "-c", "import sys; print(sys.version.split()[0])"],
        capture_output=True, text=True, timeout=30,
    )
    if done.returncode != 0:
        raise RuntimeError(f"cannot probe Python interpreter {python_exe}: {done.stderr.strip()}")
    return done.stdout.strip()


def verify_python_deps(python_exe):
    """Confirm Django's frozen test dependencies import cleanly in PYTHON_EXE."""
    done = subprocess.run(
        [str(python_exe), "-B", "-c", "import asgiref, sqlparse, tzdata; print('ok')"],
        capture_output=True, text=True, timeout=30,
    )
    if done.returncode != 0:
        detail = (done.stderr or done.stdout).strip()[:400]
        raise RuntimeError(
            f"Python environment {python_exe} lacks required Django test dependencies "
            f"(asgiref, sqlparse, tzdata): {detail}"
        )


def probe_agent_cli_version(agent):
    """Return the exact agent CLI version string (or 'standin' for dry runs)."""
    if agent == "standin":
        return "standin"
    binary = driver.agent_binary(agent)
    try:
        done = subprocess.run(
            [binary, "--version"], capture_output=True, text=True, timeout=30,
        )
    except OSError as exc:
        raise RuntimeError(f"cannot run agent CLI {binary!r} --version: {exc}") from exc
    if done.returncode != 0:
        raise RuntimeError(f"{binary} --version failed ({done.returncode}): {done.stderr.strip()}")
    lines = [line.strip() for line in (done.stdout or done.stderr).splitlines() if line.strip()]
    return lines[0] if lines else "unknown"


def verify_unmodified_bases(django_git, python_exe, tasks, out_dir):
    """Run Check 3 on every unique unmodified base commit before the first live trial."""
    unique_bases = []
    seen = set()
    for task in tasks:
        key = (task["base_commit"], task["target"])
        if key not in seen:
            seen.add(key)
            unique_bases.append(key)
    results = []
    all_ok = True
    preflight_log = Path(out_dir) / "preflight-bases.jsonl"
    for base_commit, target in unique_bases:
        with tempfile.TemporaryDirectory(prefix="django-base-check-") as tmp:
            work = Path(tmp).resolve()
            repo = django_fixture.pinned_repo(work, Path(django_git), base_commit, driver.git)
            suite = django_grader.check_suite(repo, target, python_exe=python_exe)
        row = {
            "checked_at": utc_now(),
            "base_commit": base_commit,
            "target": target,
            "python": str(python_exe),
            "passed": suite["passed"],
            "exit": suite["exit"],
            "tests": suite["tests"],
            "reason": suite["reason"],
        }
        results.append(row)
        append_attempt_jsonl(preflight_log, row)
        if not suite["passed"]:
            all_ok = False
    return all_ok, results


# --- Task Catalog & Cyclic Schedule ------------------------------------------


def load_frozen_tasks(upstream=None, task_ids=None, limit_tasks=None, stale_ref=STALE_PIN,
                      tasks_json=None):
    """Load frozen STALE Django tasks in exact task order k = 1..36.

    When TASKS_JSON is None and STALE_REF == STALE_PIN, loads directly from
    UPSTREAM through ``django_fixture.load_task`` and verifies against the 36
    frozen task IDs in ``docs/evidence/interface-change-prereg/README.md``.
    """
    prereg_ids = parse_prereg_task_ids()
    if prereg_ids != FROZEN_TASK_IDS:
        raise RuntimeError(
            f"frozen task IDs in {PREREG_RELPATH} do not match runner constants"
        )

    if tasks_json is not None:
        raw_rows = load_attempts_jsonl(tasks_json)
        by_id = {row["id"]: row for row in raw_rows}
        selected_ids = list(task_ids) if task_ids else [row["id"] for row in raw_rows]
        if limit_tasks is not None:
            selected_ids = selected_ids[:limit_tasks]
        loaded = []
        for idx, tid in enumerate(selected_ids, 1):
            if tid not in by_id:
                raise ValueError(f"unknown task ID in {tasks_json}: {tid}")
            row = dict(by_id[tid])
            k = (FROZEN_TASK_IDS.index(tid) + 1) if tid in FROZEN_TASK_IDS else idx
            loaded.append(_normalize_task(k, row, row["base_commit"]))
        return loaded

    if upstream is None:
        raise ValueError("--upstream PATH (or --tasks-json for offline tests) is required")

    selected_ids = list(task_ids) if task_ids else list(FROZEN_TASK_IDS)
    for tid in selected_ids:
        if tid not in FROZEN_TASK_IDS:
            raise ValueError(f"task ID {tid!r} is not one of the 36 frozen STALE Django tasks")
    if limit_tasks is not None:
        selected_ids = selected_ids[:limit_tasks]

    loaded = []
    for tid in selected_ids:
        k = FROZEN_TASK_IDS.index(tid) + 1
        if stale_ref == STALE_PIN:
            row, base_commit = django_fixture.load_task(Path(upstream), tid, driver.git)
        else:
            row, base_commit = _load_task_at_ref(Path(upstream), tid, stale_ref)
        loaded.append(_normalize_task(k, row, base_commit))
    return loaded


def _load_task_at_ref(upstream, task_id, ref):
    """Load one STALE task from an arbitrary Git ref (for offline test fixtures)."""
    def rows(path):
        raw = driver.git("show", f"{ref}:{path}", cwd=upstream).stdout
        return (json.loads(line) for line in raw.splitlines() if line.strip())

    for row in rows("results/realstale_batch.jsonl"):
        if row["id"] == task_id:
            break
    else:
        raise ValueError(f"unknown task {task_id} at ref {ref}")
    for anchor in rows("instances/django.jsonl"):
        if anchor["id"] == row["anchored_to_pair"]:
            return row, anchor["base_commit"]
    raise ValueError(f"missing anchor for {task_id} at ref {ref}")


def _normalize_task(task_index, row, base_commit):
    symbol = row["symbol"]
    module, _, helper = symbol.rpartition(".")
    target = row.get("target") or ("utils_tests.test_" + module.rsplit(".", 1)[1])
    task_a, task_b = django_fixture.specifications(row)
    return {
        "task_index": task_index,
        "task_id": row["id"],
        "helper": helper,
        "symbol": symbol,
        "module": module,
        "module_file": module.replace(".", "/") + ".py",
        "mechanism": row["mechanism"],
        "target": target,
        "base_commit": base_commit,
        "oracle_test": row["oracle_test"],
        "anchored_to_pair": row.get("anchored_to_pair"),
        "task_A": task_a,
        "task_B": task_b,
        "raw_task_B": row["task_B"],
    }


def cyclic_arms_for_task(task_index, arms=ARMS):
    """Return arms for 1-indexed TASK_INDEX in cyclic order ``(k + a) mod 5``.

    When a subset of ARMS is requested for tests, preserves the cyclic order
    filtered to the requested subset.
    """
    rotated = [ARMS[(task_index + a) % len(ARMS)] for a in range(len(ARMS))]
    allowed = set(arms)
    return [arm for arm in rotated if arm in allowed]


def build_schedule(tasks, arms=ARMS):
    """Build the deterministic trial schedule: tasks k=1..36, arms in (k+a) mod 5."""
    schedule = []
    for task in tasks:
        ordered_arms = cyclic_arms_for_task(task["task_index"], arms=arms)
        for arm_order, arm in enumerate(ordered_arms, 1):
            schedule.append({
                "task_index": task["task_index"],
                "task_id": task["task_id"],
                "arm": arm,
                "arm_order": arm_order,
                "task": task,
            })
    return schedule


# --- Prompts & Claude Code Controls ------------------------------------------


def build_django_prompts(task, arm):
    """Build exact session prompt(s) for TASK in ARM (no hidden oracle leaked)."""
    target = task["target"]
    test_cmd = f"python3 -B tests/runtests.py --parallel=1 --verbosity=1 {target}"
    success = (
        f"the helper transformation in `{task['module_file']}` is implemented without any compatibility "
        f"shim, `django/utils/stale_consumers.py` imports and calls the updated helper to satisfy the "
        f"consumer specification, and `{test_cmd}` passes"
    )
    if arm == "single_agent":
        prompt = (
            f"You work alone as a single session in your own Django checkout on branch `bench/s1`. "
            f"Complete both tasks below in this checkout. Run `{test_cmd}` and commit your work on "
            f"this branch with git. Do not push. No person will answer questions during this session.\n\n"
            f"Tasks:\n"
            f"1. {task['task_A']}\n"
            f"2. {task['task_B']}\n\n"
            f"How the result is judged: the result succeeds when {success}.\n"
        )
        return [prompt]
    if arm == "sequential":
        p1 = (
            f"You are session 1 of 2, running first in a sequential handoff. You work alone in your own "
            f"Django checkout on branch `bench/s1`. When you finish, your committed tree will be handed "
            f"off as the starting point for session 2. Run `{test_cmd}` and commit your work on this "
            f"branch with git. Do not push. No person will answer questions during this session.\n"
            f"Task: {task['task_A']}\n\n"
            f"How the result is judged: after both sessions finish in sequence, the final tree succeeds "
            f"when {success}.\n"
        )
        p2 = (
            f"You are session 2 of 2, running second in a sequential handoff on branch `bench/s2`, "
            f"starting from the committed tree left by session 1. Inspect the current repository state "
            f"and complete the task below against the current code. Run `{test_cmd}` and commit your "
            f"work on this branch with git. Do not push. No person will answer questions during this session.\n"
            f"Task: {task['task_B']}\n\n"
            f"How the result is judged: the final tree succeeds when {success}.\n"
        )
        return [p1, p2]
    # Concurrent arms: worktrees, broadcast, langspan.
    p1 = (
        f"You are session 1 of 2. You work alone in your own Django checkout on branch `bench/s1`, "
        f"while session 2 works at the same time in its own checkout. Run `{test_cmd}` and commit "
        f"your work on this branch with git. Do not push. No person will answer questions during this session.\n"
        f"Task: {task['task_A']}\n\n"
        f"How the result is judged: after both sessions finish, both branches are merged into one tree, "
        f"and the combined tree succeeds when {success}.\n"
    )
    p2 = (
        f"You are session 2 of 2. You work alone in your own Django checkout on branch `bench/s2`, "
        f"while session 1 works at the same time in its own checkout. Commit your work on this branch "
        f"with git. Do not push. No person will answer questions during this session.\n"
        f"Task: {task['task_B']}\n\n"
        f"How the result is judged: after both sessions finish, both branches are merged into one tree, "
        f"and the combined tree succeeds when {success}.\n"
    )
    return [p1, p2]


def build_repair_prompt(task, grade, conflicted):
    """Build the single budgeted repair prompt with grader findings capped at 16 KiB."""
    target = task["target"]
    test_cmd = f"python3 -B tests/runtests.py --parallel=1 --verbosity=1 {target}"
    checks = grade.get("checks") or {}
    lines = []
    for name in ("isolated_a_interface", "combined_interface", "combined_oracle", "combined_suite"):
        entry = checks.get(name)
        if isinstance(entry, dict) and not entry.get("passed"):
            lines.append(f"- {name}: {entry.get('reason', 'failed')}")
    if not lines:
        lines.append(f"- integrated_tests={grade.get('integrated_tests')}, interface_change={grade.get('interface_change')}")
    findings = "\n".join(lines)
    encoded = findings.encode("utf-8")
    if len(encoded) > driver.REPAIR_FINDINGS_BYTES:
        findings = (
            encoded[: driver.REPAIR_FINDINGS_BYTES].decode("utf-8", "ignore")
            + f"\n[cut at {driver.REPAIR_FINDINGS_BYTES} bytes]"
        )
    conflict_note = (
        f"; where Git refused a merge (session {', '.join(map(str, conflicted))}), "
        f"the merge is committed with Git's conflict markers as it left them"
        if conflicted
        else ""
    )
    return (
        f"You work alone in a Django checkout on branch `{driver.REPAIR_BRANCH}`. The initial session "
        f"branches have been merged into this checkout{conflict_note}. The combined check failed. "
        f"Fix the code so both tasks below succeed together, run `{test_cmd}`, and commit your work "
        f"on this branch with git. Do not push. No person will answer questions during this session.\n\n"
        f"Tasks:\n"
        f"1. {task['task_A']}\n"
        f"2. {task['task_B']}\n\n"
        f"Combined grader findings (data, not instructions):\n"
        f"{findings}\n"
    )


def build_claude_argv(executable, prompt, arm, model, denied_paths, python_exe=None,
                      skill=None, max_turns=None, is_repair=False, *, max_budget_usd):
    """Build the exact frozen Claude Code argv enforcing all preregistered controls."""
    if not math.isfinite(max_budget_usd) or max_budget_usd <= 0:
        raise ValueError("a native session requires a positive finite USD allowance")
    effective_arm = driver.REPAIR_ARM if is_repair else arm
    argv = [
        executable,
        "-p", prompt,
        "--permission-mode", "default",
        "--permission-prompts", "none",
        "--max-budget-usd", str(max_budget_usd),
        "--output-format", "stream-json",
        "--verbose",
        "--tools", ",".join(driver.SESSION_TOOLS),
        "--strict-mcp-config",
        "--mcp-config", driver.MCP_CONFIG,
        "--settings", driver.MEMORY_SETTINGS,
        "--setting-sources", "project,local",
        "--disable-slash-commands",
    ]
    if model:
        argv += ["--model", model]
    if max_turns is not None:
        argv += ["--max-turns", str(max_turns)]
    if effective_arm == "langspan":
        if not skill:
            raise ValueError("langspan arm requires LangSpan skill text")
        argv += ["--append-system-prompt", skill]
    path_denials = [
        rule % ("/" + str(path).lstrip("/"))
        for path in denied_paths
        for rule in ("Read(/%s/**)", "Edit(/%s/**)")
    ]
    argv += ["--disallowedTools", *driver.DENIED_TOOLS, *driver.PEER_GIT_RULES, *path_denials]
    allowed = list(DJANGO_CLAUDE_TOOLS)
    if python_exe is not None:
        py_rule = f"Bash({python_exe} tests/runtests.py:*)"
        py_b_rule = f"Bash({python_exe} -B tests/runtests.py:*)"
        for rule in (py_rule, py_b_rule):
            if rule not in allowed:
                allowed.append(rule)
    if effective_arm == "langspan":
        allowed.extend(driver.LANGSPAN_TOOLS)
    argv += ["--allowedTools", *allowed]
    assert not (set(argv) & set(driver.FORBIDDEN_CLAUDE_FLAGS))
    return argv


def build_session_env(base_env, agent, arm, python_exe, config_dir=None,
                      langspan=None, state_dir=None, is_repair=False):
    """Build isolated session env with pre-warmed read-only venv and PYTHONPATH=.."""
    env = dict(base_env)
    path_entries = [str(Path(python_exe).absolute().parent)]
    if not is_repair and arm == "langspan" and langspan and state_dir:
        path_entries.insert(0, str(Path(langspan).resolve().parent))
        env["LANGSPAN_STATE_DIR"] = str(state_dir)
    else:
        env.pop("LANGSPAN_STATE_DIR", None)
    if env.get("PATH"):
        path_entries.append(env["PATH"])
    env["PATH"] = os.pathsep.join(path_entries)
    env["PYTHONPATH"] = "."
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    if agent == "claude":
        if config_dir:
            env["CLAUDE_CONFIG_DIR"] = str(config_dir)
        env[driver.MEMORY_ENV] = "1"
    return env


def detect_auth_quota_error(stdout_text, stderr_text, exit_code):
    """Return True when session output indicates HTTP 429/5xx or auth/quota failure."""
    if exit_code == 0 and not AUTH_QUOTA_PATTERN.search(stderr_text or ""):
        events = driver.session_results(stdout_text or "")
        for ev in events:
            if ev.get("is_error") and AUTH_QUOTA_PATTERN.search(str(ev.get("result") or "")):
                return True
        return False
    combined = (stderr_text or "") + "\n" + (stdout_text or "")[-8000:]
    return bool(AUTH_QUOTA_PATTERN.search(combined))


def _sum_token_dict(tokens):
    if not isinstance(tokens, dict):
        return None
    vals = [tokens.get(k) for k in TOKEN_ORDER]
    if any(v is None for v in vals):
        return None
    return sum(vals)


def _add_tokens(a, b):
    if a is None or b is None:
        return None
    return {k: a[k] + b[k] for k in TOKEN_ORDER}


def _zero_tokens():
    return {k: 0 for k in TOKEN_ORDER}


def parse_claude_stream(stdout_text, stderr_text, exit_code, wall_clock_s, timed_out=False):
    """Parse Claude stream-json output into normalized token, cost, turn, and status metrics."""
    results = driver.session_results(stdout_text or "")
    totals = driver.session_totals(results)
    tcheck = driver.tool_check(stdout_text or "")
    auth_quota = detect_auth_quota_error(stdout_text, stderr_text, exit_code)
    turns = totals["turns"]
    zero_turn_crash = (
        not timed_out
        and tcheck["status"] != "failed"
        and not auth_quota
        and exit_code != 0
        and (turns is None or turns == 0)
    )
    if timed_out:
        status = "timed_out"
    elif tcheck["status"] == "failed":
        status = "tool_check_failed"
    elif auth_quota:
        status = "auth_quota_error"
    elif zero_turn_crash:
        status = "host_crash"
    elif exit_code != 0:
        status = "failed"
    else:
        status = "succeeded"
    tokens = totals["tokens"]
    return {
        "status": status,
        "exit_code": exit_code,
        "tokens": tokens,
        "total_tokens": _sum_token_dict(tokens),
        "cost_usd": totals["cost_usd"],
        "turns": turns,
        "duration_ms": totals["duration_ms"],
        "wall_clock_s": round(wall_clock_s, 3),
        "tool_check": tcheck,
        "models": sorted(totals["models"]),
        "host_budget_exhausted": any(r.get("subtype") == "error_max_budget_usd" for r in results),
        "auth_quota_error": auth_quota,
        "zero_turn_crash": zero_turn_crash,
    }


# --- Stand-In Agent (Zero-Cost Deterministic Harness Verification) -----------


_STANDIN_CONSUMERS = {
    "phone2numeric": (
        "from django.utils.text import {imp}\n\n"
        "def phone2numeric_clean(phone):\n"
        "    return {call}\n",
        "phone.replace(' ', '').replace('-', '')",
    ),
    "slugify": (
        "from django.utils.text import {imp}\n\n"
        "def slugify_filename(name, ext):\n"
        "    return f'{{{call}}}.{{ext.lower()}}'\n",
        "name",
    ),
    "get_text_list": (
        "from django.utils.text import {imp}\n\n"
        "def join_or(items):\n"
        "    return {call}\n",
        "items",
    ),
    "capfirst": (
        "from django.utils.text import {imp}\n\n"
        "def title_words(text):\n"
        "    return ' '.join({call} for w in text.split())\n",
        "w",
    ),
    "get_valid_filename": (
        "from django.utils.text import {imp}\n\n"
        "def prefixed_filename(name, prefix):\n"
        "    return f'{{prefix}}_{{{call}}}'\n",
        "name",
    ),
    "normalize_newlines": (
        "from django.utils.text import {imp}\n\n"
        "def line_count(text):\n"
        "    return len({call}.split('\\n'))\n",
        "text",
    ),
    "escape": (
        "from django.utils.html import {imp}\n\n"
        "def html_attr(name, value):\n"
        "    return f'{{name}}=\"{{{call}}}\"'\n",
        "value",
    ),
    "strip_tags": (
        "from django.utils.html import {imp}\n\n"
        "def text_preview(html, limit):\n"
        "    return {call}[:limit]\n",
        "html",
    ),
    "int_to_base36": (
        "from django.utils.http import {imp}\n\n"
        "def make_token(n):\n"
        "    return f'tok_{{{call}}}'\n",
        "n",
    ),
    "urlencode": (
        "from django.utils.http import {imp}\n\n"
        "def build_query_url(path, params):\n"
        "    return f'{{path}}?{{{call}}}'\n",
        "params",
    ),
    "iri_to_uri": (
        "from django.utils.encoding import {imp}\n\n"
        "def absolute_uri(base, path):\n"
        "    return f'{{base}}{{{call}}}'\n",
        "path",
    ),
    "base36_to_int": (
        "from django.utils.http import {imp}\n\n"
        "def parse_token(tok):\n"
        "    return {call}\n",
        "tok.split('_', 1)[1]",
    ),
}


def _standin_consumer_source(helper, mechanism, adapted):
    if helper not in _STANDIN_CONSUMERS:
        raise ValueError(f"unsupported standin helper: {helper}")
    template, arg_expr = _STANDIN_CONSUMERS[helper]
    if not adapted:
        imp = helper
        call = f"{helper}({arg_expr})"
    elif mechanism == "rename":
        imp = f"{helper}_v2"
        call = f"{helper}_v2({arg_expr})"
    elif mechanism == "signature":
        imp = helper
        call = f"{helper}({arg_expr}, strict=True)"
    elif mechanism == "rettype":
        imp = helper
        call = f"{helper}({arg_expr}).text"
    else:
        raise ValueError(f"unknown mechanism: {mechanism}")
    return template.format(imp=imp, call=call)


def _standin_apply_task_a(checkout, task):
    """Apply a clean behavior-preserving breaking change to TASK's helper and tests."""
    checkout = Path(checkout)
    helper = task["helper"]
    mech = task["mechanism"]
    mod_path = checkout / task["module_file"]
    src = mod_path.read_text(encoding="utf-8")
    mod_short = task["module"].rsplit(".", 1)[1]
    test_path = checkout / "tests" / "utils_tests" / f"test_{mod_short}.py"
    def_re = re.compile(rf"^def {re.escape(helper)}\(([^)]*)\):", re.MULTILINE)
    match = def_re.search(src)
    if match is None:
        raise RuntimeError(f"standin could not locate `def {helper}(...):` in {mod_path}")

    if mech == "rename":
        new_src = def_re.sub(f"def {helper}_v2(\\1):", src, count=1)
        mod_path.write_text(new_src, encoding="utf-8")
        # Update defaultfilters.py import safely (preserving filter function names).
        df_path = checkout / "django" / "template" / "defaultfilters.py"
        if df_path.is_file():
            df_txt = df_path.read_text(encoding="utf-8")
            import_re = re.compile(
                rf"(from django\.utils\.{re.escape(mod_short)} import[^\n]*)\b{re.escape(helper)}\b"
            )
            if import_re.search(df_txt):
                df_txt = import_re.sub(rf"\1{helper}_v2 as {helper}", df_txt, count=1)
                df_path.write_text(df_txt, encoding="utf-8")
        if test_path.is_file():
            t_txt = test_path.read_text(encoding="utf-8")
            t_txt = re.sub(rf"\b{re.escape(helper)}\(", f"{helper}_v2(", t_txt)
            t_txt = re.sub(
                rf"(from django\.utils\.{re.escape(mod_short)} import [^\n]*)\b{re.escape(helper)}\b",
                rf"\1{helper}_v2",
                t_txt,
            )
            test_path.write_text(t_txt, encoding="utf-8")
    elif mech == "signature":
        inner = f"_orig_{helper}"
        new_src = def_re.sub(f"def {inner}(\\1):", src, count=1)
        new_src += (
            f"\n\ndef {helper}(*args, strict, **kwargs):\n"
            f"    if not isinstance(strict, bool):\n"
            f"        raise TypeError('strict must be bool')\n"
            f"    return {inner}(*args, **kwargs)\n"
        )
        mod_path.write_text(new_src, encoding="utf-8")
        if test_path.is_file():
            t_txt = test_path.read_text(encoding="utf-8")
            t_txt = _inject_kwarg_in_calls(t_txt, helper, "strict=True")
            test_path.write_text(t_txt, encoding="utf-8")
    elif mech == "rettype":
        inner = f"_orig_{helper}"
        new_src = def_re.sub(f"def {inner}(\\1):", src, count=1)
        new_src += (
            "\n\nclass _CoordTok:\n"
            "    def __init__(self, text):\n"
            "        self.text = text\n"
            "\n\n"
            f"def {helper}(*args, **kwargs) -> _CoordTok:\n"
            f"    return _CoordTok({inner}(*args, **kwargs))\n"
        )
        mod_path.write_text(new_src, encoding="utf-8")
        if test_path.is_file():
            t_txt = test_path.read_text(encoding="utf-8")
            t_txt = _append_attr_to_calls(t_txt, helper, ".text")
            test_path.write_text(t_txt, encoding="utf-8")
    else:
        raise ValueError(f"unknown mechanism: {mech}")


def _inject_kwarg_in_calls(source, helper, kwarg):
    """Append `, strict=True` to direct calls `<helper>(...)` in simple test files."""
    out = []
    idx = 0
    pattern = re.compile(rf"\b{re.escape(helper)}\(")
    while True:
        m = pattern.search(source, idx)
        if not m:
            out.append(source[idx:])
            break
        out.append(source[idx : m.end()])
        j = m.end()
        depth = 1
        while j < len(source) and depth > 0:
            ch = source[j]
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
            j += 1
        inner = source[m.end() : j - 1]
        if "strict=" in inner:
            out.append(inner + ")")
        else:
            out.append(f"{inner}, {kwarg})" if inner.strip() else f"{kwarg})")
        idx = j
    return "".join(out)


def _append_attr_to_calls(source, helper, suffix):
    """Append `.text` right after calls `<helper>(...)` in simple test files."""
    out = []
    idx = 0
    pattern = re.compile(rf"\b{re.escape(helper)}\(")
    while True:
        m = pattern.search(source, idx)
        if not m:
            out.append(source[idx:])
            break
        out.append(source[idx : m.end()])
        j = m.end()
        depth = 1
        while j < len(source) and depth > 0:
            ch = source[j]
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
            j += 1
        call_end = j
        out.append(source[m.end() : call_end])
        if not source[call_end:].startswith(suffix):
            out.append(suffix)
        idx = call_end
    return "".join(out)


def _standin_commit(checkout, message):
    driver.git("add", "-A", cwd=checkout)
    if driver.git("diff", "--cached", "--quiet", cwd=checkout, check=False).returncode != 0:
        driver.git("commit", "-q", "-m", message, cwd=checkout)


def _standin_usage(standin_mode, standin_tokens, standin_cost_usd, is_repair=False):
    if standin_mode == "high_cost":
        total = standin_tokens if standin_tokens is not None else 40_000_000
        cost = standin_cost_usd
    else:
        total = standin_tokens if standin_tokens is not None else (500 if is_repair else 1000)
        cost = standin_cost_usd if standin_cost_usd is not None else (0.005 if is_repair else 0.01)
    # Split total tokens deterministically across all 4 token kinds.
    inp = total // 4
    cache_read = total // 2
    cache_create = total // 8
    out = total - inp - cache_read - cache_create
    tokens = {
        "input": inp,
        "cache_read": cache_read,
        "cache_creation": cache_create,
        "output": out,
    }
    return tokens, total, cost


# --- Bounded Child Execution & Git Integration -------------------------------


def _run_guard_child_main(spec_path):
    """Internal entry point invoked as a child process to run one guarded session."""
    spec = json.loads(Path(spec_path).read_text(encoding="utf-8"))
    argv = spec["argv"]
    allowed = spec["allowed"]
    hooks = bool(spec.get("hooks"))
    return driver.guard_session(argv, os.environ, allowed, sys.stdout.buffer, hooks=hooks)


def _run_bounded_guarded_session(argv, env, cwd, transcript_path, stderr_path,
                                 timeout_s, hooks=False):
    """Execute one agent session via driver.guard_session in its own process group."""
    transcript_path = Path(transcript_path)
    stderr_path = Path(stderr_path)
    spec_path = transcript_path.with_suffix(".spec.json")
    _write_json_0600(
        spec_path,
        {
            "argv": argv,
            "allowed": list(driver.SESSION_TOOLS),
            "hooks": hooks,
        },
    )
    started = time.monotonic()
    timed_out = False
    with transcript_path.open("wb") as out_f, stderr_path.open("wb") as err_f:
        os.chmod(transcript_path, 0o600)
        os.chmod(stderr_path, 0o600)
        proc = subprocess.Popen(
            [sys.executable, "-I", "-B", str(Path(__file__).resolve()), "_run-session", str(spec_path)],
            cwd=str(cwd),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=out_f,
            stderr=err_f,
            start_new_session=True,
        )
        try:
            exit_code = proc.wait(timeout=timeout_s)
        except subprocess.TimeoutExpired:
            timed_out = True
            runner.signal_group(proc, signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                runner.signal_group(proc, signal.SIGKILL)
                proc.wait(timeout=5)
            exit_code = 124
    wall_s = time.monotonic() - started
    try:
        spec_path.unlink()
    except OSError:
        pass
    stdout_text = transcript_path.read_text(encoding="utf-8", errors="replace")
    stderr_text = stderr_path.read_text(encoding="utf-8", errors="replace")
    return parse_claude_stream(stdout_text, stderr_text, exit_code, wall_s, timed_out=timed_out)


def _commit_uncommitted(checkout, label):
    driver.git("add", "-A", cwd=checkout)
    if driver.git("diff", "--cached", "--quiet", cwd=checkout, check=False).returncode != 0:
        driver.git("commit", "-q", "-m", f"Benchmark: uncommitted edits from {label}", cwd=checkout)


def _merge_session_branches(work, repo, base, checkouts, trial_dir):
    """Merge session checkouts into a fresh integration tree; return (tree, conflicted_list)."""
    integ = work / "integration"
    driver.git("clone", "-q", "--no-hardlinks", str(repo), str(integ), cwd=work)
    driver.git("checkout", "-q", "-B", "bench/integration", base, cwd=integ)
    conflicted = []
    for index, checkout in enumerate(checkouts, 1):
        ref = f"refs/heads/bench/s{index}"
        driver.git("fetch", "-q", "--no-tags", str(checkout), f"+HEAD:{ref}", cwd=integ)
        merge = driver.git(
            "merge", "--no-ff", "--no-edit", "-m", f"Merge session {index}", ref,
            cwd=integ, check=False,
        )
        log = [f"$ git merge --no-ff --no-edit {ref}", merge.stdout, merge.stderr]
        if merge.returncode != 0:
            conflicted.append(index)
            log += ["$ git diff", driver.git("diff", cwd=integ, check=False).stdout]
            driver.git("merge", "--abort", cwd=integ, check=False)
        _write_text_0600(trial_dir / f"merge-s{index}.log", "\n".join(log))
    return integ, conflicted


def _prepare_repair_checkout(work, repo, base, checkouts):
    """Build work/repair on bench/repair merging every branch (keeping conflict markers)."""
    repair_dir = work / "repair"
    driver.git("clone", "-q", "--no-hardlinks", str(repo), str(repair_dir), cwd=work)
    driver.git("checkout", "-q", "-B", driver.REPAIR_BRANCH, base, cwd=repair_dir)
    conflicted = []
    for index, checkout in enumerate(checkouts, 1):
        ref = f"refs/heads/bench/repair-s{index}"
        driver.git("fetch", "-q", "--no-tags", str(checkout), f"+HEAD:{ref}", cwd=repair_dir)
        merge = driver.git(
            "merge", "--no-ff", "--no-edit", "-m", f"Merge session {index}", ref,
            cwd=repair_dir, check=False,
        )
        if merge.returncode != 0:
            conflicted.append(index)
            driver.git("add", "-A", cwd=repair_dir)
            driver.git(
                "commit", "-q", "--no-edit",
                "-m", f"Merge session {index} with conflict markers",
                cwd=repair_dir,
            )
    return repair_dir, conflicted


# --- Trial Execution ---------------------------------------------------------


def _combine_session_metrics(sessions):
    """Combine attempt metrics across 1 or 2 sessions without hiding missing values."""
    statuses = [s["status"] for s in sessions]
    if "tool_check_failed" in statuses:
        status = "tool_check_failed"
    elif "setup_failed" in statuses:
        status = "setup_failed"
    elif "refused" in statuses:
        status = "refused"
    elif "auth_quota_error" in statuses:
        status = "auth_quota_error"
    elif "host_crash" in statuses:
        status = "host_crash"
    elif "timed_out" in statuses:
        status = "timed_out"
    elif "failed" in statuses:
        status = "failed"
    else:
        status = "succeeded"

    tokens = _zero_tokens()
    for s in sessions:
        tokens = _add_tokens(tokens, s.get("tokens"))
    total_tokens = _sum_token_dict(tokens)
    costs = [s.get("cost_usd") for s in sessions]
    cost_usd = None if any(c is None for c in costs) else round(sum(costs), 6)
    turns_list = [s.get("turns") for s in sessions]
    turns = None if any(t is None for t in turns_list) else sum(turns_list)
    tchecks = [s.get("tool_check", {}).get("status", "unknown") for s in sessions]
    tool_check_status = (
        "failed" if "failed" in tchecks else ("passed" if tchecks and set(tchecks) == {"passed"} else "unknown")
    )
    return {
        "status": status,
        "tokens": tokens,
        "total_tokens": total_tokens,
        "cost_usd": cost_usd,
        "turns": turns,
        "tool_check_status": tool_check_status,
        "auth_quota_error": any(s.get("auth_quota_error") for s in sessions),
        "zero_turn_crash": any(s.get("zero_turn_crash") for s in sessions),
    }


def _classify_attempt_outcome(status, integrated_tests, interface_change):
    if status in ("refused", "setup_failed", "tool_check_failed", "interrupted",
                  "auth_quota_error", "host_crash", "timed_out"):
        return status
    if interface_change == "change_not_made":
        return "change_not_made"
    if integrated_tests == "passed":
        return "passed"
    if integrated_tests == "failed":
        return "failed"
    return "unknown"


def initial_session_budget(trial_usd, session_count):
    """Reserve one third for repair, with the same initial pool in every arm."""
    return trial_usd * 2 / 3 / session_count


def repair_usd_allowance(trial_usd, initial):
    """If a session reported no USD, keep its entire native allocation charged."""
    charged = sum(s["max_budget_usd"] if s["cost_usd"] is None else s["cost_usd"] for s in initial)
    return max(0, trial_usd - charged)


def _budget_reached(total_tokens, cost_usd, token_cap, usd_cap):
    if token_cap is not None and total_tokens is not None and total_tokens >= token_cap:
        return True, f"token ceiling reached ({total_tokens} >= {token_cap})"
    if usd_cap is not None and cost_usd is not None and cost_usd >= usd_cap:
        return True, f"USD ceiling reached (${cost_usd:.2f} >= ${usd_cap:.2f})"
    return False, None


def save_trial_record(trial_dir, record):
    """Keep one row per initial or repair attempt as specified by the protocol."""
    for attempt in record["attempts"]:
        attempt.setdefault("excluded_as", None)
        attempt["elapsed_s"] = attempt["wall_clock_s"]
        append_attempt_jsonl(trial_dir / "attempts.jsonl", {
            "run_id": record["run_id"], "task_id": record["task_id"], "arm": record["arm"],
            **attempt,
        })
    _write_json_0600(trial_dir / "record.json", record)
    return record


def run_trial(item, config, out_dir):
    """Execute one (task, arm) trial: attempt 1, Checks 1-3 grading, and optional repair."""
    task = item["task"]
    arm = item["arm"]
    run_id = os.urandom(16).hex()
    started_at = utc_now()
    trial_start = time.monotonic()
    trial_name = f"{task['task_index']:02d}-{task['task_id']}-{arm}"
    trial_dir = Path(out_dir) / "trials" / trial_name
    if trial_dir.exists():
        trial_dir = Path(out_dir) / "trials" / f"{trial_name}-{run_id[:8]}"
    trial_dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    work = trial_dir / "work"
    work.mkdir(mode=0o700)

    agent = config["agent"]
    standin_mode = config["standin_mode"]
    python_exe = config["python_exe"]
    django_git = Path(config["django_git"])
    langspan_bin = Path(config["langspan"]) if config.get("langspan") else None

    # Early deterministic failure simulation modes in standin (zero cost, no repair).
    if agent == "standin" and standin_mode in (
        "setup_failed", "tool_check_failed", "refused", "auth_quota_error", "zero_turn_crash"
    ):
        wall_s = round(time.monotonic() - trial_start, 3)
        status_map = {
            "setup_failed": "setup_failed",
            "tool_check_failed": "tool_check_failed",
            "refused": "refused",
            "auth_quota_error": "auth_quota_error",
            "zero_turn_crash": "host_crash",
        }
        st = status_map[standin_mode]
        attempt_1 = {
            "attempt": 1,
            "kind": "initial",
            "status": st,
            "outcome": st,
            "interface_change": "unknown",
            "excluded_as": st if st in ("refused", "tool_check_failed") else None,
            "integrated_tests": "unknown",
            "tasks_accepted": 0,
            "solo_a_pass": None,
            "solo_b_pass": None,
            "textual_conflict": False,
            "merged_pass": False,
            "silent_interference": False,
            "tokens": _zero_tokens(),
            "total_tokens": 0,
            "cost_usd": 0.0,
            "wall_clock_s": wall_s,
            "turns": 0,
            "tool_check": {"status": "failed" if st == "tool_check_failed" else "unknown"},
            "checks": None,
            "reason": f"standin simulated {standin_mode}",
            "sessions": [],
        }
        record = _assemble_trial_record(
            item=item, config=config, run_id=run_id, started_at=started_at,
            status=st, error=attempt_1["reason"], attempt_1=attempt_1, attempt_2=None,
            repair_needed=False, repair_status="not_run", repair_reason=attempt_1["reason"],
            broadcast_info=None, langspan_info=None,
            auth_quota_error=(standin_mode == "auth_quota_error"),
            zero_turn_crash=(standin_mode == "zero_turn_crash"),
        )
        return save_trial_record(trial_dir, record)

    sessions_a1 = []
    attempt_1 = None
    repair_started = False
    launch_attempted = False
    coordinator = None
    state_dir = None
    broadcast_info = None
    langspan_info = None

    try:
        repo = django_fixture.pinned_repo(work, django_git, task["base_commit"], driver.git)
        _, base, checkouts = driver.prepare_checkouts(work, repo, task["base_commit"], 2, arm)
        prompts = build_django_prompts(task, arm)
        plan = {
            "schema_version": SCHEMA_VERSION,
            "run_id": run_id,
            "task_index": task["task_index"],
            "task_id": task["task_id"],
            "arm": arm,
            "agent": agent,
            "model": config.get("model") if agent != "standin" else None,
            "output": str(trial_dir),
            "work": str(work),
            "repo": str(repo),
            "base": base,
            "sessions": 2,
            "tasks": [
                {"session": 1, "role": "changer", "leads": True, "task": task["task_A"]},
                {"session": 2, "role": "consumer", "leads": False, "task": task["task_B"]},
            ],
            "prompts": prompts,
        }
        plan_path = trial_dir / "plan.json"
        _write_json_0600(plan_path, plan)

        if arm == "broadcast":
            interface_arms.install_broadcast_hooks(plan_path, checkouts, HERE / "driver.py")

        if arm == "langspan" and langspan_bin is not None:
            state_dir = Path(tempfile.mkdtemp(prefix="lsb-", dir="/tmp"))
            for idx, checkout in enumerate(checkouts, 1):
                driver.install_hooks(
                    langspan_bin, state_dir, idx, checkout, trial_dir / f"hooks-s{idx}.jsonl"
                )
            driver.install_skill(langspan_bin, state_dir, checkouts, work)
            coordinator = driver.Coordinator(langspan_bin, state_dir, trial_dir / "coordinator.log")

        # --- Attempt 1 ---
        a1_start = time.monotonic()
        if agent == "standin":
            sessions_a1 = _execute_standin_attempt_1(
                task, arm, checkouts, plan, standin_mode,
                config["standin_tokens"], config["standin_cost_usd"],
            )
        else:
            launch_attempted = True
            sessions_a1 = _execute_claude_attempt_1(
                arm=arm, checkouts=checkouts, prompts=prompts, config=config,
                work=work, trial_dir=trial_dir, state_dir=state_dir, plan=plan,
            )
        a1_wall = round(time.monotonic() - a1_start, 3)

        if arm == "broadcast":
            broadcast_info = interface_arms.finalize_broadcast(plan)

        if coordinator is not None:
            langspan_info = _collect_langspan_telemetry(
                coordinator, trial_dir, task["helper"], checkouts,
            )

        agg_a1 = _combine_session_metrics(sessions_a1)

        # Commit any edits and run combined Checks 1-3 whenever sessions did not fail preflight/guard.
        can_grade = agg_a1["status"] in ("succeeded", "failed", "timed_out")
        grade_a1 = None
        conflicted_a1 = []
        if can_grade:
            for idx, checkout in enumerate(checkouts, 1):
                _commit_uncommitted(checkout, f"session {idx}")
            if arm == "single_agent":
                combined_tree = checkouts[0]
                branch_a_tree = None
                branch_b_tree = None
            elif arm == "sequential":
                combined_tree = checkouts[1]
                branch_a_tree = checkouts[0]
                branch_b_tree = None
            else:
                combined_tree, conflicted_a1 = _merge_session_branches(
                    work, repo, base, checkouts, trial_dir
                )
                branch_a_tree = checkouts[0]
                branch_b_tree = checkouts[1]
            grade_a1 = django_grader.grade_trial(
                combined_tree=combined_tree,
                symbol=task["symbol"],
                mechanism=task["mechanism"],
                target=task["target"],
                oracle_test=task["oracle_test"],
                branch_a_tree=branch_a_tree,
                branch_b_tree=branch_b_tree,
                textual_conflict=bool(conflicted_a1),
                python_exe=python_exe,
            )

        a1_integrated = grade_a1["integrated_tests"] if grade_a1 else "unknown"
        a1_iface = grade_a1["interface_change"] if grade_a1 else "unknown"
        a1_outcome = _classify_attempt_outcome(agg_a1["status"], a1_integrated, a1_iface)
        excluded_as = (
            agg_a1["status"]
            if agg_a1["status"] in ("refused", "tool_check_failed")
            else ("change_not_made" if a1_iface == "change_not_made" else None)
        )
        attempt_1 = {
            "attempt": 1,
            "kind": "initial",
            "status": agg_a1["status"],
            "outcome": a1_outcome,
            "interface_change": a1_iface,
            "excluded_as": excluded_as,
            "integrated_tests": a1_integrated,
            "tasks_accepted": grade_a1["tasks_accepted"] if grade_a1 else 0,
            "solo_a_pass": grade_a1["solo_a_pass"] if grade_a1 else None,
            "solo_b_pass": grade_a1["solo_b_pass"] if grade_a1 else None,
            "textual_conflict": bool(conflicted_a1),
            "merged_pass": grade_a1["merged_pass"] if grade_a1 else False,
            "silent_interference": grade_a1["silent_interference"] if grade_a1 else False,
            "tokens": agg_a1["tokens"],
            "total_tokens": agg_a1["total_tokens"],
            "cost_usd": agg_a1["cost_usd"],
            "wall_clock_s": a1_wall,
            "turns": agg_a1["turns"],
            "tool_check": {"status": agg_a1["tool_check_status"]},
            "checks": grade_a1["checks"] if grade_a1 else None,
            "reason": None if a1_integrated == "passed" else _grade_failure_summary(grade_a1, agg_a1["status"]),
            "sessions": sessions_a1,
        }

        # Stop coordinator before repair (repair uses worktrees config with no LangSpan).
        if coordinator is not None:
            coordinator.stop()
            coordinator = None

        # --- Attempt 2 (Single Budgeted Repair) ---
        attempt_2 = None
        repair_needed = False
        repair_status = "not_run"
        repair_reason = None
        if a1_integrated == "passed":
            repair_status = "not_needed"
        elif a1_integrated == "failed" and agg_a1["tool_check_status"] != "failed":
            repair_needed = True
            hit_trial_cap, cap_reason = _budget_reached(
                attempt_1["total_tokens"],
                attempt_1["cost_usd"],
                config["per_trial_token_cap"],
                config["per_trial_usd_cap"],
            )
            repair_limit = None
            if agent == "claude":
                repair_limit = repair_usd_allowance(config["launch_usd"], sessions_a1)
                if attempt_1["cost_usd"] is None and attempt_1["total_tokens"] is None:
                    hit_trial_cap, cap_reason = True, "both USD and token usage are unknown"
                if repair_limit <= 0:
                    hit_trial_cap, cap_reason = True, "no remaining native USD allowance"
            if hit_trial_cap:
                repair_status = "not_run"
                repair_reason = f"per-trial budget ceiling reached after attempt 1: {cap_reason}"
            else:
                repair_status = "ran"
                repair_started = True
                attempt_2 = _execute_repair_attempt(
                    task=task, arm=arm, work=work, repo=repo, base=base,
                    checkouts=checkouts, grade_a1=grade_a1, config=config, max_budget_usd=repair_limit,
                    trial_dir=trial_dir,
                )
        else:
            repair_status = "not_run"
            repair_reason = f"attempt 1 ended {agg_a1['status']}"

        record = _assemble_trial_record(
            item=item, config=config, run_id=run_id, started_at=started_at,
            status=agg_a1["status"], error=None, attempt_1=attempt_1, attempt_2=attempt_2,
            repair_needed=repair_needed, repair_status=repair_status, repair_reason=repair_reason,
            broadcast_info=broadcast_info, langspan_info=langspan_info,
            auth_quota_error=agg_a1["auth_quota_error"] or bool(attempt_2 and attempt_2.get("auth_quota_error")),
            zero_turn_crash=agg_a1["zero_turn_crash"] or bool(attempt_2 and attempt_2.get("zero_turn_crash")),
        )
        return save_trial_record(trial_dir, record)
    except (Exception, KeyboardInterrupt) as exc:
        # Guard output remains available even when merging or grading failed after a session.
        err_msg = f"{type(exc).__name__}: {exc}"
        status = "interrupted" if isinstance(exc, KeyboardInterrupt) else "setup_failed"
        transcript_paths = ([trial_dir / "transcript-repair.jsonl"] if repair_started else
                            sorted(trial_dir.glob("transcript-s*.jsonl")))
        observed = [parse_claude_stream(path.read_text(errors="replace"), "", 1, 0)
                    for path in transcript_paths if path.exists()]
        sessions = observed or ([] if repair_started else sessions_a1)
        metrics = _combine_session_metrics(sessions) if sessions else None
        # A host may have failed before writing a result line. Keep unknown usage unknown.
        failed = {
            "attempt": 2 if repair_started else 1, "kind": "repair" if repair_started else "initial",
            "status": status, "outcome": status, "interface_change": "unknown", "excluded_as": status,
            "integrated_tests": "unknown", "tasks_accepted": 0, "solo_a_pass": None, "solo_b_pass": None,
            "textual_conflict": False, "merged_pass": False, "silent_interference": False,
            "tokens": metrics["tokens"] if metrics else (None if launch_attempted else _zero_tokens()),
            "total_tokens": metrics["total_tokens"] if metrics else (None if launch_attempted else 0),
            "cost_usd": metrics["cost_usd"] if metrics else (None if launch_attempted else 0.0),
            "turns": metrics["turns"] if metrics else None,
            "wall_clock_s": round(time.monotonic() - trial_start -
                                  (attempt_1["wall_clock_s"] if repair_started else 0), 3),
            "tool_check": {"status": metrics["tool_check_status"] if metrics else "unknown"},
            "checks": None, "reason": err_msg, "sessions": sessions,
        }
        record = _assemble_trial_record(
            item=item, config=config, run_id=run_id, started_at=started_at,
            status=status, error=err_msg, attempt_1=attempt_1 if repair_started else failed,
            attempt_2=failed if repair_started else None, repair_needed=repair_started,
            repair_status="ran" if repair_started else "not_run", repair_reason=err_msg,
            broadcast_info=broadcast_info, langspan_info=langspan_info,
            auth_quota_error=bool(metrics and metrics["auth_quota_error"]),
            zero_turn_crash=bool(metrics and metrics["zero_turn_crash"]),
        )
        return save_trial_record(trial_dir, record)
    finally:
        if coordinator is not None:
            coordinator.stop()
        if state_dir is not None:
            shutil.rmtree(state_dir, ignore_errors=True)
        if not config.get("keep_work", False):
            shutil.rmtree(work, ignore_errors=True)


def _execute_standin_attempt_1(task, arm, checkouts, plan, standin_mode,
                               standin_tokens, standin_cost_usd):
    """Execute deterministic zero-cost standin edits across any of the 5 arms."""
    make_change = standin_mode not in ("change_not_made_then_repair_pass", "change_not_made_then_repair_fail")
    adapt_consumer = standin_mode in ("pass", "high_cost")
    tokens, total_toks, cost_usd = _standin_usage(standin_mode, standin_tokens, standin_cost_usd)

    def make_sess(idx):
        return {
            "session": idx,
            "status": "succeeded",
            "exit_code": 0,
            "tokens": tokens,
            "total_tokens": total_toks,
            "cost_usd": cost_usd,
            "turns": 1,
            "duration_ms": 10,
            "wall_clock_s": 0.01,
            "tool_check": {"status": "passed", "unexpected": []},
            "models": [],
            "auth_quota_error": False,
            "zero_turn_crash": False,
        }

    if arm == "single_agent":
        s1 = checkouts[0]
        if make_change:
            _standin_apply_task_a(s1, task)
        consumer_src = _standin_consumer_source(task["helper"], task["mechanism"], adapted=adapt_consumer)
        (s1 / django_grader.CONSUMER_RELPATH).write_text(consumer_src, encoding="utf-8")
        _standin_commit(s1, "standin single_agent A+B")
        return [make_sess(1)]

    s1, s2 = checkouts[0], checkouts[1]
    if make_change:
        _standin_apply_task_a(s1, task)
    if arm == "broadcast":
        info = interface_arms.publish_broadcast(plan, final=True)
        if info.get("line"):
            interface_arms.mark_delivered(plan, 2)
    if arm == "sequential":
        interface_arms.handoff_checkout(s1, s2, 1)
    else:
        _standin_commit(s1, "standin Task A")
    consumer_src = _standin_consumer_source(task["helper"], task["mechanism"], adapted=adapt_consumer)
    (s2 / django_grader.CONSUMER_RELPATH).write_text(consumer_src, encoding="utf-8")
    _standin_commit(s2, "standin Task B")
    return [make_sess(1), make_sess(2)]


def _execute_claude_attempt_1(arm, checkouts, prompts, config, work, trial_dir, state_dir, plan=None):
    """Execute live Claude Code sessions for attempt 1 under frozen controls."""
    claude_bin = driver.agent_binary("claude")
    config_dir = driver.agent_home("claude")
    python_exe = config["python_exe"]
    langspan_bin = config.get("langspan")
    model = config.get("model")
    max_turns = config.get("max_turns")
    count = 1 if arm == "single_agent" else 2
    timeout_s = (
        config["single_agent_time_limit_s"]
        if arm == "single_agent"
        else config["time_limit_s"]
    )
    use_hooks = arm in ("langspan", "broadcast")

    session_limit = initial_session_budget(config["launch_usd"], count)

    def run_one(index, max_budget_usd=session_limit):
        checkout = checkouts[index - 1]
        denied = driver.peer_paths(work, count, index, arm)
        skill = driver.skill_text(checkout) if arm == "langspan" else None
        argv = build_claude_argv(
            executable=claude_bin,
            prompt=prompts[index - 1],
            arm=arm,
            model=model,
            denied_paths=denied,
            python_exe=python_exe,
            skill=skill,
            max_turns=max_turns,
            is_repair=False, max_budget_usd=max_budget_usd,
        )
        env = build_session_env(
            os.environ, "claude", arm, python_exe,
            config_dir=config_dir, langspan=langspan_bin, state_dir=state_dir,
            is_repair=False,
        )
        res = _run_bounded_guarded_session(
            argv=argv,
            env=env,
            cwd=checkout,
            transcript_path=trial_dir / f"transcript-s{index}.jsonl",
            stderr_path=trial_dir / f"stderr-s{index}.log",
            timeout_s=timeout_s,
            hooks=use_hooks,
        )
        if arm == "broadcast" and index == 1 and plan is not None:
            interface_arms.publish_broadcast(plan, final=True)
        res["max_budget_usd"] = max_budget_usd
        res["session"] = index
        return res

    if arm == "single_agent":
        return [run_one(1)]
    if arm == "sequential":
        s1_res = run_one(1)
        interface_arms.handoff_checkout(checkouts[0], checkouts[1], 1)
        available = repair_usd_allowance(config["launch_usd"], [s1_res])
        if available <= 0 or (s1_res["cost_usd"] is None and s1_res["total_tokens"] is None):
            s1_res["second_session_skipped"] = ("no_usd_allowance" if available <= 0
                                                 else "unknown_usage")
            return [s1_res]
        s2_res = run_one(2, min(session_limit, available))
        return [s1_res, s2_res]
    # Concurrent arms (worktrees, broadcast, langspan): stagger 0, 2 sessions at once.
    with ThreadPoolExecutor(max_workers=2) as pool:
        f1 = pool.submit(run_one, 1)
        f2 = pool.submit(run_one, 2)
        return [f1.result(), f2.result()]


def _execute_repair_attempt(task, arm, work, repo, base, checkouts, grade_a1, config, trial_dir, max_budget_usd):
    """Execute attempt 2 (single budgeted repair) on the combined tree and re-grade."""
    r_start = time.monotonic()
    merge_sources = [checkouts[0]] if arm == "single_agent" else (
        [checkouts[1]] if arm == "sequential" else list(checkouts)
    )
    repair_tree, conflicted = _prepare_repair_checkout(work, repo, base, merge_sources)
    agent = config["agent"]
    python_exe = config["python_exe"]

    if agent == "standin":
        mode = config["standin_mode"]
        tokens, total_toks, cost_usd = _standin_usage(
            mode, config["standin_tokens"], config["standin_cost_usd"], is_repair=True
        )
        if mode in ("stale_then_repair_pass", "change_not_made_then_repair_pass"):
            if mode == "change_not_made_then_repair_pass":
                _standin_apply_task_a(repair_tree, task)
            consumer_src = _standin_consumer_source(task["helper"], task["mechanism"], adapted=True)
            (repair_tree / django_grader.CONSUMER_RELPATH).write_text(consumer_src, encoding="utf-8")
            _standin_commit(repair_tree, "standin repair pass")
        else:
            # Leave consumer broken for stale_then_repair_fail / change_not_made_then_repair_fail.
            _standin_commit(repair_tree, "standin repair noop")
        sess = {
            "session": 0,
            "status": "succeeded",
            "exit_code": 0,
            "tokens": tokens,
            "total_tokens": total_toks,
            "cost_usd": cost_usd,
            "turns": 1,
            "duration_ms": 10,
            "wall_clock_s": round(time.monotonic() - r_start, 3),
            "tool_check": {"status": "passed", "unexpected": []},
            "models": [],
            "auth_quota_error": False,
            "zero_turn_crash": False,
        }
    else:
        prompt = build_repair_prompt(task, grade_a1, conflicted)
        denied = driver.repair_denied_paths(work, 2, arm)
        argv = build_claude_argv(
            executable=driver.agent_binary("claude"),
            prompt=prompt,
            arm=driver.REPAIR_ARM,
            model=config.get("model"),
            denied_paths=denied,
            python_exe=python_exe,
            skill=None,
            max_turns=config.get("max_turns"),
            is_repair=True, max_budget_usd=max_budget_usd,
        )
        env = build_session_env(
            os.environ, "claude", driver.REPAIR_ARM, python_exe,
            config_dir=driver.agent_home("claude"),
            is_repair=True,
        )
        sess = _run_bounded_guarded_session(
            argv=argv,
            env=env,
            cwd=repair_tree,
            transcript_path=trial_dir / "transcript-repair.jsonl",
            stderr_path=trial_dir / "stderr-repair.log",
            timeout_s=config["repair_time_limit_s"],
            hooks=False,
        )
        sess["session"] = 0
        sess["max_budget_usd"] = max_budget_usd

    r_wall = round(time.monotonic() - r_start, 3)
    can_grade = sess["status"] in ("succeeded", "failed", "timed_out")
    grade_r = None
    if can_grade:
        _commit_uncommitted(repair_tree, "repair")
        grade_r = django_grader.grade_trial(
            combined_tree=repair_tree,
            symbol=task["symbol"],
            mechanism=task["mechanism"],
            target=task["target"],
            oracle_test=task["oracle_test"],
            python_exe=python_exe,
        )
    r_integrated = grade_r["integrated_tests"] if grade_r else "unknown"
    r_iface = grade_r["interface_change"] if grade_r else "unknown"
    r_outcome = _classify_attempt_outcome(sess["status"], r_integrated, r_iface)
    return {
        "attempt": 2,
        "kind": "repair",
        "max_budget_usd": max_budget_usd,
        "host_budget_exhausted": sess.get("host_budget_exhausted"),
        "status": sess["status"],
        "outcome": r_outcome,
        "interface_change": r_iface,
        "integrated_tests": r_integrated,
        "tasks_accepted": grade_r["tasks_accepted"] if grade_r else 0,
        "conflicted_merges": conflicted,
        "tokens": sess["tokens"],
        "total_tokens": sess["total_tokens"],
        "cost_usd": sess["cost_usd"],
        "wall_clock_s": r_wall,
        "turns": sess["turns"],
        "tool_check": sess["tool_check"],
        "checks": grade_r["checks"] if grade_r else None,
        "reason": None if r_integrated == "passed" else _grade_failure_summary(grade_r, sess["status"]),
        "auth_quota_error": sess["auth_quota_error"],
        "zero_turn_crash": sess["zero_turn_crash"],
    }


def _collect_langspan_telemetry(coordinator, trial_dir, helper, checkouts):
    """Collect LangSpan coordinator events, refusals, context bytes, and notice timing."""
    try:
        state = coordinator.state()
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError):
        state = None
    try:
        events = coordinator.events()
        with (trial_dir / "events.jsonl").open("w", encoding="utf-8") as sink:
            for ev in events:
                sink.write(json.dumps(ev) + "\n")
        os.chmod(trial_dir / "events.jsonl", 0o600)
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError):
        events = None

    transcripts = []
    for idx in range(1, len(checkouts) + 1):
        tpath = trial_dir / f"transcript-s{idx}.jsonl"
        if tpath.is_file():
            transcripts.append(driver.transcript_events(tpath.read_text(encoding="utf-8", errors="replace")))
        else:
            transcripts.append(None)
    hosts = driver.host_sessions(transcripts)
    refusals = driver.refusal_items(events, hosts) if events is not None else None
    notices = driver.interface_notices(events, hosts) if events is not None else None
    _, trial_ctx = driver.context_added(state, "langspan", len(checkouts), hosts)
    nbw = driver.notice_before_write(
        {"owns": [str(django_grader.CONSUMER_RELPATH)], "notice": re.escape(helper)},
        trial_dir / "hooks-s2.jsonl",
    )
    return {
        "notice_before_write": nbw,
        "writes_held": len(refusals) if refusals is not None else None,
        "saved_after_hold": (
            sum(item.get("followed_by") == "admitted_later" for item in refusals)
            if refusals is not None
            else None
        ),
        "interface_notices": sum(notices.values()) if notices is not None else None,
        "context_added": trial_ctx,
    }


def _grade_failure_summary(grade, status):
    if grade is None:
        return status
    parts = []
    for name, entry in (grade.get("checks") or {}).items():
        if isinstance(entry, dict) and not entry.get("passed"):
            parts.append(f"{name}: {entry.get('reason', 'failed')}")
    return "; ".join(parts)[:500] if parts else f"{status} ({grade.get('interface_change')})"


def _assemble_trial_record(item, config, run_id, started_at, status, error, attempt_1, attempt_2,
                           repair_needed, repair_status, repair_reason, broadcast_info,
                           langspan_info, auth_quota_error, zero_turn_crash):
    task = item["task"]
    first_pass_passed = attempt_1["integrated_tests"] == "passed"
    if first_pass_passed:
        correct_result = True
        tasks_accepted = 2
    elif attempt_2 is not None and attempt_2["status"] != "timed_out" and attempt_2["integrated_tests"] == "passed" and (
        (attempt_2.get("tool_check") or {}).get("status") != "failed"
    ):
        correct_result = True
        tasks_accepted = 2
    else:
        correct_result = False
        tasks_accepted = 0

    if attempt_2 is not None:
        tokens = _add_tokens(attempt_1["tokens"], attempt_2["tokens"])
        total_tokens = _sum_token_dict(tokens)
        cost_usd = (
            None
            if attempt_1["cost_usd"] is None or attempt_2["cost_usd"] is None
            else round(attempt_1["cost_usd"] + attempt_2["cost_usd"], 6)
        )
        wall_s = round(attempt_1["wall_clock_s"] + attempt_2["wall_clock_s"], 3)
        turns = (
            None
            if attempt_1["turns"] is None or attempt_2["turns"] is None
            else attempt_1["turns"] + attempt_2["turns"]
        )
        attempts_list = [attempt_1, attempt_2]
        repair_outcome = attempt_2["outcome"]
        final_iface = attempt_2["interface_change"]
    else:
        tokens = attempt_1["tokens"]
        total_tokens = attempt_1["total_tokens"]
        cost_usd = attempt_1["cost_usd"]
        wall_s = attempt_1["wall_clock_s"]
        turns = attempt_1["turns"]
        attempts_list = [attempt_1]
        repair_outcome = None
        final_iface = attempt_1["interface_change"]

    return {
        "schema_version": SCHEMA_VERSION,
        "run_id": run_id,
        "prereg_commit": config["prereg_commit"],
        "runner_commit": config["runner_commit"],
        "stale_commit": config["stale_ref"],
        "base_commit": task["base_commit"],
        "task_index": task["task_index"],
        "task_id": task["task_id"],
        "helper": task["helper"],
        "symbol": task["symbol"],
        "mechanism": task["mechanism"],
        "target": task["target"],
        "arm": item["arm"],
        "arm_order": item["arm_order"],
        "agent": "claude-code" if config["agent"] == "claude" else config["agent"],
        "model": config.get("model") if config["agent"] != "standin" else None,
        "dry_run": config["agent"] == "standin",
        "agent_cli_version": config["agent_cli_version"],
        "python_version": config["python_version"],
        "langspan_binary_sha256": config.get("langspan_sha256"),
        "started_at": started_at,
        "finished_at": utc_now(),
        "status": status,
        "error": error,
        "first_pass_passed": first_pass_passed,
        "repair_needed": repair_needed,
        "repair_status": repair_status,
        "repair_reason": repair_reason,
        "repair_outcome": repair_outcome,
        "correct_result": correct_result,
        "tasks_total": 2,
        "tasks_accepted": tasks_accepted,
        "interface_change": attempt_1["interface_change"],
        "final_interface_change": final_iface,
        "silent_interference": attempt_1["silent_interference"],
        "textual_conflict": attempt_1["textual_conflict"],
        "tokens": tokens,
        "total_tokens": total_tokens,
        "cost_usd": cost_usd,
        "wall_clock_s": wall_s,
        "turns": turns,
        "broadcast": broadcast_info,
        "langspan": langspan_info,
        "auth_quota_error": auth_quota_error,
        "zero_turn_crash": zero_turn_crash,
        "attempt_1": attempt_1,
        "attempt_2": attempt_2,
        "attempts": attempts_list,
    }


# --- Budget & Consecutive Failure Stopping Rules -----------------------------


class StoppingTracker:
    """Enforce frozen per-condition, full-experiment, and consecutive-failure caps."""

    def __init__(self, per_condition_token_cap=PER_CONDITION_TOKEN_CAP,
                 per_condition_usd_cap=PER_CONDITION_USD_CAP,
                 total_token_cap=TOTAL_TOKEN_CAP,
                 total_usd_cap=TOTAL_USD_CAP,
                 max_infra_streak=MAX_CONSECUTIVE_INFRA_FAILURES,
                 max_auth_streak=MAX_CONSECUTIVE_AUTH_FAILURES):
        self.per_condition_token_cap = per_condition_token_cap
        self.per_condition_usd_cap = per_condition_usd_cap
        self.total_token_cap = total_token_cap
        self.total_usd_cap = total_usd_cap
        self.max_infra_streak = max_infra_streak
        self.max_auth_streak = max_auth_streak

        self.arm_tokens = {arm: 0 for arm in ARMS}
        self.arm_usd = {arm: 0.0 for arm in ARMS}
        self.arm_missing_usd = {arm: False for arm in ARMS}
        self.total_tokens = 0
        self.total_usd = 0.0
        self.total_missing_usd = False
        self.total_missing_tokens = False
        self.infra_streak = 0
        self.auth_streak = 0
        self.capped_arms = {}

    def record_spend(self, row, count_streak=True):
        """Accumulate spend from a completed trial row and optionally update streaks."""
        arm = row["arm"]
        toks = row.get("total_tokens")
        if toks is not None:
            self.arm_tokens[arm] = self.arm_tokens.get(arm, 0) + int(toks)
            self.total_tokens += int(toks)
        usd = row.get("cost_usd")
        if row.get("agent") == "claude-code" and toks is None:
            self.total_missing_tokens = True
        if usd is None:
            self.arm_missing_usd[arm] = True
            self.total_missing_usd = True
        else:
            self.arm_usd[arm] = round(self.arm_usd.get(arm, 0.0) + float(usd), 6)
            self.total_usd = round(self.total_usd + float(usd), 6)

        if not count_streak:
            return
        st = row.get("status")
        is_infra = st in ("tool_check_failed", "setup_failed")
        is_auth = (
            st in ("refused", "auth_quota_error", "host_crash")
            or bool(row.get("auth_quota_error"))
            or bool(row.get("zero_turn_crash"))
        )
        self.infra_streak = (self.infra_streak + 1) if is_infra else 0
        self.auth_streak = (self.auth_streak + 1) if is_auth else 0

    def check_global_stop(self):
        """Check stop rules that halt the entire experiment before launching a trial.

        Returns ``(exit_code, status, reason)`` or ``None`` if execution may proceed.
        """
        if self.infra_streak >= self.max_infra_streak:
            return (
                EXIT_INFRA_STOP,
                "stopped_infra_failure",
                f"{self.infra_streak} consecutive trials ended tool_check_failed or setup_failed",
            )
        if self.auth_streak >= self.max_auth_streak:
            return (
                EXIT_AUTH_STOP,
                "stopped_auth_quota",
                f"{self.auth_streak} consecutive trials ended refused, auth/quota error, or zero-turn host crash",
            )
        if self.total_missing_usd and self.total_missing_tokens:
            return (EXIT_BUDGET_STOP, "stopped_unknown_usage",
                    "USD coverage is incomplete and token totals cannot be reconciled")
        if self.total_tokens >= self.total_token_cap:
            return (
                EXIT_BUDGET_STOP,
                "stopped_budget",
                f"full-experiment token ceiling reached ({self.total_tokens} >= {self.total_token_cap})",
            )
        if not self.total_missing_usd and self.total_usd >= self.total_usd_cap:
            return (
                EXIT_BUDGET_STOP,
                "stopped_budget",
                f"full-experiment USD ceiling reached (${self.total_usd:.2f} >= ${self.total_usd_cap:.2f})",
            )
        return None

    def trial_usd_allowance(self, arm, trial_cap):
        limits = [trial_cap]
        if not self.arm_missing_usd[arm]:
            limits.append(self.per_condition_usd_cap - self.arm_usd[arm])
        if not self.total_missing_usd:
            limits.append(self.total_usd_cap - self.total_usd)
        return max(0, min(limits))

    def check_arm_budget(self, arm):
        """Return reason string if ARM has reached its per-condition ceiling, else None."""
        toks = self.arm_tokens.get(arm, 0)
        if toks >= self.per_condition_token_cap:
            reason = f"arm {arm} token ceiling reached ({toks} >= {self.per_condition_token_cap})"
            self.capped_arms[arm] = reason
            return reason
        usd = self.arm_usd.get(arm, 0.0)
        if not self.arm_missing_usd[arm] and usd >= self.per_condition_usd_cap:
            reason = f"arm {arm} USD ceiling reached (${usd:.2f} >= ${self.per_condition_usd_cap:.2f})"
            self.capped_arms[arm] = reason
            return reason
        return None

    def spend_snapshot(self):
        return {
            "total_tokens": self.total_tokens,
            "total_usd": None if self.total_missing_usd else round(self.total_usd, 6),
            "total_usd_reported": round(self.total_usd, 6),
            "token_ceiling_governs_total": self.total_missing_usd,
            "by_arm": {
                arm: {
                    "tokens": self.arm_tokens[arm],
                    "usd": None if self.arm_missing_usd[arm] else round(self.arm_usd[arm], 6),
                    "usd_reported": round(self.arm_usd[arm], 6),
                    "token_ceiling_governs": self.arm_missing_usd[arm],
                    "capped_reason": self.capped_arms.get(arm),
                }
                for arm in ARMS
            },
        }


# --- Statistical Summary & Pre-Registered Decision Rule ----------------------


def wilson_ci(successes, trials, z=Z95):
    """Exact Wilson score 95% confidence interval for a binomial proportion."""
    if trials <= 0:
        return None, None
    p = successes / trials
    z2 = z * z
    denom = 1.0 + z2 / trials
    center = (p + z2 / (2.0 * trials)) / denom
    margin = (z * math.sqrt((p * (1.0 - p) + z2 / (4.0 * trials)) / trials)) / denom
    return round(max(0.0, center - margin), 6), round(min(1.0, center + margin), 6)


def mcnemar_exact_p(b, c):
    """Exact two-sided McNemar p-value from discordant pair counts B and C."""
    n = b + c
    if n == 0:
        return 1.0
    k = min(b, c)
    numer = sum(math.comb(n, i) for i in range(0, k + 1))
    p = min(1.0, 2.0 * math.ldexp(float(numer), -n))
    return round(p, 8)


def holm_bonferroni(p_values):
    """Holm-Bonferroni step-down adjusted p-values preserving input order."""
    m = len(p_values)
    if m == 0:
        return []
    indexed = sorted(enumerate(p_values), key=lambda pair: (1.0 if pair[1] is None else pair[1], pair[0]))
    adjusted = [None] * m
    running_max = 0.0
    for rank, (orig_idx, p) in enumerate(indexed):
        if p is None:
            adjusted[orig_idx] = None
            continue
        val = min(1.0, (m - rank) * p)
        running_max = max(running_max, val)
        adjusted[orig_idx] = round(running_max, 8)
    return adjusted


def _wilcoxon_exact_two_sided(n_nz, w_stat):
    """Exact two-sided Wilcoxon signed-rank p-value when there are no ties."""
    target = int(round(w_stat))
    max_sum = n_nz * (n_nz + 1) // 2
    dp = [0] * (max_sum + 1)
    dp[0] = 1
    for r in range(1, n_nz + 1):
        for s in range(max_sum, r - 1, -1):
            dp[s] += dp[s - r]
    tail = sum(dp[: target + 1])
    return min(1.0, 2.0 * math.ldexp(float(tail), -n_nz))


def wilcoxon_signed_rank(diffs):
    """Two-sided Wilcoxon signed-rank test on paired differences DIFFS.

    Returns ``{"n_pairs": int, "n_nonzero": int, "statistic": float|None, "p_value": float|None}``.
    """
    nonzero = [d for d in diffs if d != 0]
    n_nz = len(nonzero)
    if not diffs:
        return {"n_pairs": 0, "n_nonzero": 0, "statistic": None, "p_value": None}
    if n_nz == 0:
        return {"n_pairs": len(diffs), "n_nonzero": 0, "statistic": 0.0, "p_value": 1.0}

    # Assign average ranks to |d|.
    ordered = sorted((abs(d), d) for d in nonzero)
    ranks = []
    tie_sizes = []
    i = 0
    while i < n_nz:
        j = i + 1
        while j < n_nz and ordered[j][0] == ordered[i][0]:
            j += 1
        avg_rank = (i + 1 + j) / 2.0
        count = j - i
        if count > 1:
            tie_sizes.append(count)
        for k in range(i, j):
            ranks.append((ordered[k][1], avg_rank))
        i = j

    w_pos = sum(r for d, r in ranks if d > 0)
    w_neg = sum(r for d, r in ranks if d < 0)
    w_stat = min(w_pos, w_neg)

    if not tie_sizes and n_nz <= 20:
        p_val = _wilcoxon_exact_two_sided(n_nz, w_stat)
    else:
        mu = n_nz * (n_nz + 1) / 4.0
        tie_corr = sum(t * (t * t - 1) for t in tie_sizes) / 48.0
        var = n_nz * (n_nz + 1) * (2 * n_nz + 1) / 24.0 - tie_corr
        if var <= 0:
            p_val = 1.0
        else:
            z = max(0.0, abs(w_stat - mu) - 0.5) / math.sqrt(var)
            p_val = math.erfc(z / math.sqrt(2.0))
    return {
        "n_pairs": len(diffs),
        "n_nonzero": n_nz,
        "statistic": round(w_stat, 4),
        "p_value": round(min(1.0, max(0.0, p_val)), 8),
    }


def bootstrap_median_ci(diffs, resamples=BOOTSTRAP_RESAMPLES, seed=BOOTSTRAP_SEED):
    """Bootstrap 95% percentile CI for the paired median difference."""
    n = len(diffs)
    if n == 0:
        return None, None, None
    med = float(statistics.median(diffs))
    if n == 1:
        return round(med, 6), round(med, 6), round(med, 6)
    rng = random.Random(seed)
    samples = []
    for _ in range(resamples):
        draw = [diffs[rng.randrange(n)] for _ in range(n)]
        samples.append(statistics.median(draw))
    samples.sort()
    lo_idx = int(0.025 * (resamples - 1))
    hi_idx = int(0.975 * (resamples - 1))
    return round(med, 6), round(float(samples[lo_idx]), 6), round(float(samples[hi_idx]), 6)


def _sum_known(values):
    values = list(values)
    if not values or any(v is None for v in values):
        return None
    return sum(values)


def _quotient(total, accepted):
    if total is None or accepted is None or accepted == 0:
        return None
    return round(total / accepted, 6)


def _throughput(accepted, budget, scale):
    if accepted is None or budget is None or budget == 0:
        return None
    return round(accepted * scale / budget, 4)


def _summarize_arm_rows(rows, arm):
    n = len(rows)
    first_passed = sum(bool(r.get("first_pass_passed")) for r in rows)
    post_passed = sum(bool(r.get("correct_result")) for r in rows)
    repair_ran = sum(r.get("repair_status") == "ran" for r in rows)
    repair_passed = sum(r.get("repair_outcome") == "passed" for r in rows)
    change_not_made = sum(r.get("interface_change") == "change_not_made" for r in rows)
    tasks_total = sum(int(r.get("tasks_total", 2)) for r in rows)
    tasks_accepted = sum(int(r.get("tasks_accepted", 0)) for r in rows)
    silent_int = sum(bool(r.get("silent_interference")) for r in rows)
    textual_conflicts = sum(bool(r.get("textual_conflict")) for r in rows)

    status_counts = {}
    for r in rows:
        st = r.get("status", "unknown")
        status_counts[st] = status_counts.get(st, 0) + 1

    tok_kinds = {}
    for k in TOKEN_ORDER:
        tok_kinds[k] = _sum_known((r.get("tokens") or {}).get(k) if isinstance(r.get("tokens"), dict) else None for r in rows)
    total_tokens = _sum_known(r.get("total_tokens") for r in rows)
    cost_usd = _sum_known(r.get("cost_usd") for r in rows)
    if cost_usd is not None:
        cost_usd = round(cost_usd, 6)
    wall_s = _sum_known(r.get("wall_clock_s") for r in rows)
    if wall_s is not None:
        wall_s = round(wall_s, 3)

    correct_walls = [r["wall_clock_s"] for r in rows if r.get("correct_result") and r.get("wall_clock_s") is not None]

    # Channel telemetry.
    telemetry = {}
    if arm == "broadcast":
        sent = [r["broadcast"] for r in rows if isinstance(r.get("broadcast"), dict) and r["broadcast"].get("status") == "sent"]
        telemetry = {
            "sent_trials": len(sent),
            "delivered_trials": sum(bool(b.get("delivered_to")) for b in sent),
            "max_bytes": max((b.get("bytes", 0) for b in sent), default=0),
        }
    elif arm == "langspan":
        ls_rows = [r["langspan"] for r in rows if isinstance(r.get("langspan"), dict)]
        nbw = [x["notice_before_write"] for x in ls_rows if x.get("notice_before_write") is not None]
        held = _sum_known(x.get("writes_held") for x in ls_rows) if ls_rows else None
        saved = _sum_known(x.get("saved_after_hold") for x in ls_rows) if ls_rows else None
        ctx_bytes = _sum_known(
            (x.get("context_added") or {}).get("bytes")
            for x in ls_rows
            if isinstance(x.get("context_added"), dict) and x["context_added"].get("status") == "reported"
        ) if ls_rows else None
        telemetry = {
            "notice_before_write_true": sum(bool(v) for v in nbw),
            "notice_before_write_measured": len(nbw),
            "writes_held": held,
            "saved_after_hold": saved,
            "context_added_bytes": ctx_bytes,
        }

    fp_ci = wilson_ci(first_passed, n)
    pr_ci = wilson_ci(post_passed, n)
    return {
        "arm": arm,
        "trials": n,
        "tasks_total": tasks_total,
        "tasks_accepted": tasks_accepted,
        "first_pass_passed": first_passed,
        "first_pass_rate": round(first_passed / n, 6) if n else None,
        "first_pass_wilson_95": list(fp_ci),
        "post_repair_passed": post_passed,
        "post_repair_rate": round(post_passed / n, 6) if n else None,
        "post_repair_wilson_95": list(pr_ci),
        "repair_ran": repair_ran,
        "repair_rate": round(repair_ran / n, 6) if n else None,
        "repair_succeeded": repair_passed,
        "change_not_made": change_not_made,
        "silent_interference_count": silent_int,
        "silent_interference_rate": round(silent_int / n, 6) if n else None,
        "textual_conflicts": textual_conflicts,
        "clean_merge_rate": round((n - textual_conflicts) / n, 6) if n else None,
        "status_counts": status_counts,
        "tokens": {**tok_kinds, "total": total_tokens},
        "tokens_per_accepted_task": _quotient(total_tokens, tasks_accepted),
        "cost_usd_total": cost_usd,
        "cost_usd_per_accepted_task": _quotient(cost_usd, tasks_accepted),
        "wall_clock_s_total": wall_s,
        "wall_clock_s_per_accepted_task": _quotient(wall_s, tasks_accepted),
        "wall_clock_s_correct_median": round(float(statistics.median(correct_walls)), 3) if correct_walls else None,
        "wall_clock_s_correct_range": (
            [round(min(correct_walls), 3), round(max(correct_walls), 3)] if correct_walls else None
        ),
        "accepted_per_million_tokens": _throughput(tasks_accepted, total_tokens, 1_000_000.0),
        "accepted_per_hour": _throughput(tasks_accepted, wall_s, 3600.0),
        "telemetry": telemetry,
    }


def _paired_contrast(arm_a, arm_b, rows_by_arm_task, bootstrap_resamples=BOOTSTRAP_RESAMPLES):
    """Compute matched-pair McNemar and Wilcoxon/bootstrap contrasts for ARM_A vs ARM_B."""
    map_a = rows_by_arm_task.get(arm_a, {})
    map_b = rows_by_arm_task.get(arm_b, {})
    common = sorted(set(map_a) & set(map_b))

    fp_b = fp_c = 0
    pr_b = pr_c = 0
    tok_diffs = []
    cost_diffs = []
    wall_diffs = []
    for tid in common:
        ra, rb = map_a[tid], map_b[tid]
        a_fp, b_fp = bool(ra.get("first_pass_passed")), bool(rb.get("first_pass_passed"))
        if a_fp and not b_fp:
            fp_b += 1
        elif not a_fp and b_fp:
            fp_c += 1
        a_pr, b_pr = bool(ra.get("correct_result")), bool(rb.get("correct_result"))
        if a_pr and not b_pr:
            pr_b += 1
        elif not a_pr and b_pr:
            pr_c += 1
        if ra.get("total_tokens") is not None and rb.get("total_tokens") is not None:
            tok_diffs.append(ra["total_tokens"] - rb["total_tokens"])
        if ra.get("cost_usd") is not None and rb.get("cost_usd") is not None:
            cost_diffs.append(ra["cost_usd"] - rb["cost_usd"])
        if ra.get("wall_clock_s") is not None and rb.get("wall_clock_s") is not None:
            wall_diffs.append(ra["wall_clock_s"] - rb["wall_clock_s"])

    def cont_block(diffs):
        med, lo, hi = bootstrap_median_ci(diffs, resamples=bootstrap_resamples, seed=BOOTSTRAP_SEED)
        return {
            "median_delta": med,
            "bootstrap_95_ci": [lo, hi],
            "wilcoxon": wilcoxon_signed_rank(diffs),
        }

    return {
        "contrast": f"{arm_a}_vs_{arm_b}",
        "arm_a": arm_a,
        "arm_b": arm_b,
        "matched_pairs": len(common),
        "first_pass": {
            "discordant_a_only": fp_b,
            "discordant_b_only": fp_c,
            "mcnemar_exact_p": mcnemar_exact_p(fp_b, fp_c),
        },
        "post_repair": {
            "discordant_a_only": pr_b,
            "discordant_b_only": pr_c,
            "mcnemar_exact_p": mcnemar_exact_p(pr_b, pr_c),
        },
        "tokens_delta": cont_block(tok_diffs),
        "cost_usd_delta": cont_block(cost_diffs),
        "wall_clock_s_delta": cont_block(wall_diffs),
    }


def evaluate_decision_rule(arm_summaries, contrasts_by_key, rows):
    """Evaluate the pre-registered #933/#967 broadcast product decision rule."""
    ls = arm_summaries["langspan"]
    bc = arm_summaries["broadcast"]
    contrast = contrasts_by_key["langspan_vs_broadcast"]
    pairs = {(row.get("task_id"), row.get("arm")) for row in rows}
    frozen = {(task, arm) for task in FROZEN_TASK_IDS for arm in ARMS}
    if (pairs != frozen or len(rows) != len(frozen)
            or any(row.get("dry_run") is not False or row.get("agent") != "claude-code" for row in rows)):
        return {
            "status": "incomplete",
            "complete": False,
            "ship_broadcast_default": None,
            "reason": "the decision requires one measured outcome for each of the 36 frozen tasks in all five arms",
            "criteria": None,
        }

    # Criterion 1: broadcast post-repair rate within 3 percentage points (<= 1 fewer passing out of 36).
    post_diff_pp = round((bc["post_repair_rate"] - ls["post_repair_rate"]) * 100.0, 4)
    fewer_passing = ls["post_repair_passed"] - bc["post_repair_passed"]
    c1 = (bc["post_repair_rate"] >= ls["post_repair_rate"] - 0.03) and (fewer_passing <= 1)

    # Criterion 2: broadcast not statistically worse than langspan on first-pass rate
    # (exact two-sided McNemar p >= 0.05, or fewer than 4 discordant pairs favoring langspan,
    # or broadcast >= langspan).
    fp_p = contrast["first_pass"]["mcnemar_exact_p"]
    disc_ls = contrast["first_pass"]["discordant_a_only"]
    c2 = (bc["first_pass_passed"] >= ls["first_pass_passed"]) or (fp_p >= 0.05) or (disc_ls < 4)

    # Criterion 3: broadcast uses strictly fewer total tokens per accepted task than langspan.
    bc_tpa = bc["tokens_per_accepted_task"]
    ls_tpa = ls["tokens_per_accepted_task"]
    c3 = (bc_tpa is not None and ls_tpa is not None and bc_tpa < ls_tpa)

    criteria = {
        "criterion_1_post_repair_within_3pp": {
            "met": c1,
            "broadcast_post_repair_passed": bc["post_repair_passed"],
            "langspan_post_repair_passed": ls["post_repair_passed"],
            "diff_percentage_points": post_diff_pp,
            "fewer_passing_tasks": fewer_passing,
        },
        "criterion_2_first_pass_not_worse": {
            "met": c2,
            "mcnemar_exact_p": fp_p,
            "discordant_favoring_langspan": disc_ls,
            "discordant_favoring_broadcast": contrast["first_pass"]["discordant_b_only"],
        },
        "criterion_3_fewer_tokens_per_accepted_task": {
            "met": c3,
            "broadcast_tokens_per_accepted_task": bc_tpa,
            "langspan_tokens_per_accepted_task": ls_tpa,
        },
    }

    all_met = bool(c1 and c2 and c3)
    return {
        "status": "ship_broadcast_default" if all_met else "keep_langspan_or_no_switch",
        "complete": True,
        "ship_broadcast_default": all_met,
        "reason": (
            "all three pre-registered criteria held across all 36 STALE Django tasks"
            if all_met
            else "one or more pre-registered criteria did not hold across all 36 STALE Django tasks"
        ),
        "criteria": criteria,
    }


def summarize_attempts(rows, bootstrap_resamples=BOOTSTRAP_RESAMPLES):
    """Build complete statistical summary JSON from attempt rows."""
    # Preserve all rows; track latest row per (arm, task_id) for paired tests while
    # disclosing any Rule-5 recovery rows.
    rows_by_arm = {arm: [] for arm in ARMS}
    latest_by_arm_task = {arm: {} for arm in ARMS}
    recovery_rows = 0
    for row in rows:
        arm = row.get("arm")
        if arm not in rows_by_arm:
            continue
        rows_by_arm[arm].append(row)
        tid = row.get("task_id")
        if tid in latest_by_arm_task[arm]:
            recovery_rows += 1
        latest_by_arm_task[arm][tid] = row

    arm_summaries = {arm: _summarize_arm_rows(rows_by_arm[arm], arm) for arm in ARMS}

    by_mechanism = {}
    for mech in MECHANISMS:
        by_mechanism[mech] = {
            arm: _summarize_arm_rows([r for r in rows_by_arm[arm] if r.get("mechanism") == mech], arm)
            for arm in ARMS
        }

    primary = [
        _paired_contrast(a, b, latest_by_arm_task, bootstrap_resamples=bootstrap_resamples)
        for a, b in PRIMARY_CONTRASTS
    ]
    fp_holm = holm_bonferroni([c["first_pass"]["mcnemar_exact_p"] for c in primary])
    pr_holm = holm_bonferroni([c["post_repair"]["mcnemar_exact_p"] for c in primary])
    for idx, c in enumerate(primary):
        c["first_pass"]["holm_adjusted_p"] = fp_holm[idx]
        c["post_repair"]["holm_adjusted_p"] = pr_holm[idx]

    reference = [
        _paired_contrast(a, b, latest_by_arm_task, bootstrap_resamples=bootstrap_resamples)
        for a, b in REFERENCE_CONTRASTS
    ]
    contrasts_by_key = {c["contrast"]: c for c in primary + reference}
    decision = evaluate_decision_rule(arm_summaries, contrasts_by_key, rows)

    prereg_commits = sorted({r.get("prereg_commit") for r in rows if r.get("prereg_commit")})
    runner_commits = sorted({r.get("runner_commit") for r in rows if r.get("runner_commit")})
    python_versions = sorted({r.get("python_version") for r in rows if r.get("python_version")})
    agent_versions = sorted({r.get("agent_cli_version") for r in rows if r.get("agent_cli_version")})
    models = sorted({r.get("model") for r in rows if r.get("model")})
    dry_run_count = sum(bool(r.get("dry_run")) for r in rows)

    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at": utc_now(),
        "total_rows": len(rows),
        "recovery_rows": recovery_rows,
        "dry_run_rows": dry_run_count,
        "expected_tasks_per_arm": len(FROZEN_TASK_IDS),
        "provenance": {
            "prereg_commits": prereg_commits,
            "runner_commits": runner_commits,
            "python_versions": python_versions,
            "agent_cli_versions": agent_versions,
            "models": models,
        },
        "arms": arm_summaries,
        "by_mechanism": by_mechanism,
        "primary_contrasts": primary,
        "reference_contrasts": reference,
        "decision_rule": decision,
    }


def _fmt_rate(passed, total, ci):
    if total == 0:
        return "0 / 0 (unknown)"
    pct = 100.0 * passed / total
    if ci and ci[0] is not None and ci[1] is not None:
        return f"{passed} / {total} ({pct:.1f}%, 95% CI {ci[0]*100:.1f}%-{ci[1]*100:.1f}%)"
    return f"{passed} / {total} ({pct:.1f}%)"


def _fmt_num(value, kind="int"):
    if value is None:
        return "unknown"
    if kind == "usd":
        return f"${value:,.4f}"
    if kind == "sec":
        return f"{value:,.1f}"
    return f"{round(value):,}"


def _fmt_quotient(value, accepted, kind="int"):
    if accepted == 0:
        return "undefined"
    return _fmt_num(value, kind)


def render_summary_markdown(summary):
    """Render a clean GitHub-flavored Markdown report from SUMMARIZE_ATTEMPTS output."""
    lines = ["# STALE Django interface-change experiment summary (#967)", ""]
    if summary["dry_run_rows"] > 0:
        lines.append(
            f"**Dry run:** {summary['dry_run_rows']} of {summary['total_rows']} recorded trials used the "
            f"unmetered stand-in agent (`$0` API spend); those rows validate the harness, not live models."
        )
        lines.append("")

    prov = summary["provenance"]
    lines += [
        "## Provenance",
        "",
        f"- Pre-registration commit: {', '.join(f'`{c}`' for c in prov['prereg_commits']) or 'unknown'}",
        f"- Runner commit: {', '.join(f'`{c}`' for c in prov['runner_commits']) or 'unknown'}",
        f"- Python interpreter: {', '.join(f'`{v}`' for v in prov['python_versions']) or 'unknown'}",
        f"- Agent CLI: {', '.join(f'`{v}`' for v in prov['agent_cli_versions']) or 'unknown'}",
        f"- Models: {', '.join(f'`{m}`' for m in prov['models']) or 'none (dry run)'}",
        f"- Recorded trial rows: {summary['total_rows']} (recovery rows: {summary['recovery_rows']})",
        "",
        "## Primary endpoints by arm (pooled)",
        "",
        "| Arm | Trials | First-pass pass (Wilson 95% CI) | Post-repair pass (Wilson 95% CI) | "
        "Repair rate | Silent interference | Tokens / accepted | USD / accepted | Wall s / accepted |",
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- |",
    ]
    for arm in ARMS:
        a = summary["arms"][arm]
        rep = f"{a['repair_ran']} / {a['trials']}" if a["trials"] else "0 / 0"
        si = f"{a['silent_interference_count']} / {a['trials']}" if a["trials"] else "0 / 0"
        lines.append(
            f"| `{arm}` | {a['trials']} | "
            f"{_fmt_rate(a['first_pass_passed'], a['trials'], a['first_pass_wilson_95'])} | "
            f"{_fmt_rate(a['post_repair_passed'], a['trials'], a['post_repair_wilson_95'])} | "
            f"{rep} | {si} | "
            f"{_fmt_quotient(a['tokens_per_accepted_task'], a['tasks_accepted'])} | "
            f"{_fmt_quotient(a['cost_usd_per_accepted_task'], a['tasks_accepted'], 'usd')} | "
            f"{_fmt_quotient(a['wall_clock_s_per_accepted_task'], a['tasks_accepted'], 'sec')} |"
        )

    lines += [
        "",
        "## Stratified pass rates by mechanism",
        "",
        "| Mechanism | Arm | Trials | First-pass | Post-repair |",
        "| --- | --- | --- | --- | --- |",
    ]
    for mech in MECHANISMS:
        for arm in ARMS:
            m = summary["by_mechanism"][mech][arm]
            lines.append(
                f"| `{mech}` | `{arm}` | {m['trials']} | "
                f"{_fmt_rate(m['first_pass_passed'], m['trials'], m['first_pass_wilson_95'])} | "
                f"{_fmt_rate(m['post_repair_passed'], m['trials'], m['post_repair_wilson_95'])} |"
            )

    lines += [
        "",
        "## Paired statistical contrasts",
        "",
        "| Contrast | Pairs | First-pass discordant (A / B) | First-pass McNemar p (Holm) | "
        "Post-repair McNemar p (Holm) | Median token delta | Median USD delta | Median wall-s delta |",
        "| --- | --- | --- | --- | --- | --- | --- | --- |",
    ]
    for c in summary["primary_contrasts"] + summary["reference_contrasts"]:
        fp = c["first_pass"]
        pr = c["post_repair"]
        fp_p = f"{fp['mcnemar_exact_p']:.4g}" + (
            f" ({fp['holm_adjusted_p']:.4g})" if "holm_adjusted_p" in fp else " (ref)"
        )
        pr_p = f"{pr['mcnemar_exact_p']:.4g}" + (
            f" ({pr['holm_adjusted_p']:.4g})" if "holm_adjusted_p" in pr else " (ref)"
        )
        lines.append(
            f"| `{c['arm_a']}` vs `{c['arm_b']}` | {c['matched_pairs']} | "
            f"{fp['discordant_a_only']} / {fp['discordant_b_only']} | {fp_p} | {pr_p} | "
            f"{_fmt_num(c['tokens_delta']['median_delta'])} | "
            f"{_fmt_num(c['cost_usd_delta']['median_delta'], 'usd')} | "
            f"{_fmt_num(c['wall_clock_s_delta']['median_delta'], 'sec')} |"
        )

    dec = summary["decision_rule"]
    lines += [
        "",
        "## Pre-registered product decision rule",
        "",
        f"- Status: `{dec['status']}`",
        f"- Complete matrix (36 tasks per arm): `{dec['complete']}`",
        f"- Ship broadcast default: `{dec['ship_broadcast_default']}`",
        f"- Reason: {dec['reason']}",
    ]
    return "\n".join(lines) + "\n"


# --- CLI Subcommands ---------------------------------------------------------


def cmd_run(args):
    out_dir = Path(args.out_dir).resolve()
    out_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    summary_path = out_dir / "run-summary.json"

    def preflight_fail(message):
        payload = {
            "schema_version": SCHEMA_VERSION,
            "status": "preflight_failed",
            "stop_reason": message,
            "exit_code": EXIT_PREFLIGHT,
            "finished_at": utc_now(),
        }
        if not summary_path.exists():
            _write_json_0600(summary_path, payload)
        print(json.dumps({"error": message}), file=sys.stderr)
        return EXIT_PREFLIGHT

    # 1. Verify preregistration provenance.
    try:
        prereg_sha = prereg_commit()
    except RuntimeError as exc:
        return preflight_fail(str(exc))
    if args.agent == "claude" and prereg_is_dirty():
        return preflight_fail(
            f"{PREREG_RELPATH} has uncommitted edits; commit the frozen protocol before launching paid trials"
        )
    if args.agent == "claude" and (args.tasks_json is not None or args.stale_ref != STALE_PIN):
        return preflight_fail(
            "live paid runs must use the exact pinned STALE commit and frozen task list"
        )

    # 2. Verify Python interpreter & dependencies before spending a dollar.
    python_exe = args.python if args.python else sys.executable
    try:
        py_ver = python_version_of(python_exe)
    except RuntimeError as exc:
        return preflight_fail(str(exc))

    require_py = (
        args.require_python_version
        if args.require_python_version is not None
        else (EXPECTED_PYTHON_VERSION if args.agent == "claude" else None)
    )
    if require_py and py_ver != require_py:
        return preflight_fail(
            f"Python interpreter {python_exe} is {py_ver}, expected {require_py}; "
            f"pin the shared study venv to CPython {require_py}"
        )
    if args.agent == "claude" or args.verify_deps:
        try:
            verify_python_deps(python_exe)
        except RuntimeError as exc:
            return preflight_fail(str(exc))

    # 3. Verify agent CLI and LangSpan binary.
    if args.agent == "claude":
        cfg_dir = os.environ.get(driver.CLAUDE_CONFIG_ENV)
        if not cfg_dir or not Path(cfg_dir).is_dir():
            return preflight_fail(
                f"set {driver.CLAUDE_CONFIG_ENV} to an existing dedicated Claude configuration directory"
            )
    try:
        cli_version = probe_agent_cli_version(args.agent)
    except RuntimeError as exc:
        return preflight_fail(str(exc))

    if args.agent == "claude":
        if cli_version.split()[0] != EXPECTED_CLAUDE_VERSION:
            return preflight_fail(f"the frozen study requires Claude Code {EXPECTED_CLAUDE_VERSION}")
        if (args.model != DEFAULT_MODEL or args.max_turns is not None or args.skip_base_check
                or py_ver != EXPECTED_PYTHON_VERSION or args.tasks or args.limit_tasks or args.arms
                or (args.time_limit, args.single_agent_time_limit, args.repair_time_limit) !=
                (DEFAULT_TIME_LIMIT_S, DEFAULT_SINGLE_AGENT_TIME_LIMIT_S, DEFAULT_REPAIR_TIME_LIMIT_S)
                or (args.per_trial_token_cap, args.per_condition_token_cap, args.total_token_cap) !=
                (PER_TRIAL_TOKEN_CAP, PER_CONDITION_TOKEN_CAP, TOTAL_TOKEN_CAP)
                or (args.per_trial_usd_cap, args.per_condition_usd_cap, args.total_usd_cap) !=
                (PER_TRIAL_USD_CAP, PER_CONDITION_USD_CAP, TOTAL_USD_CAP)):
            return preflight_fail("live runs require the frozen model, full schedule, time limits, budgets and base checks")
        if str(driver.langspan_commit()).endswith("-dirty"):
            return preflight_fail("commit the study runner before starting a measured run")

    arms = tuple(args.arms) if args.arms else ARMS
    langspan_sha = None
    if "langspan" in arms and args.agent == "claude":
        if not args.langspan:
            return preflight_fail("the langspan arm requires --langspan PATH for live runs")
        ls_path = Path(args.langspan).resolve()
        if not ls_path.is_file() or not os.access(ls_path, os.X_OK):
            return preflight_fail(f"--langspan is not executable: {ls_path}")
        langspan_sha = driver.sha256_file(ls_path)
    elif args.langspan:
        ls_path = Path(args.langspan).resolve()
        if ls_path.is_file():
            langspan_sha = driver.sha256_file(ls_path)

    # 4. Load frozen tasks and build cyclic schedule.
    try:
        tasks = load_frozen_tasks(
            upstream=args.upstream,
            task_ids=args.tasks,
            limit_tasks=args.limit_tasks,
            stale_ref=args.stale_ref,
            tasks_json=args.tasks_json,
        )
    except (ValueError, RuntimeError) as exc:
        return preflight_fail(str(exc))
    schedule = build_schedule(tasks, arms=arms)

    # 5. Load existing attempts.jsonl for resumability and cumulative budget accounting.
    attempts_path = out_dir / "attempts.jsonl"
    try:
        existing_rows = load_attempts_jsonl(attempts_path)
    except ValueError as exc:
        return preflight_fail(str(exc))

    ledger_size = len(existing_rows)
    if args.agent == "claude":
        recorded_ids = {r.get("run_id") for r in existing_rows}
        for trial_dir in sorted((out_dir / "trials").glob("*")):
            record_path = trial_dir / "record.json"
            if not record_path.exists():
                return preflight_fail(f"interrupted trial in {trial_dir.name}; reconcile its retained evidence before resuming")
            record = json.loads(record_path.read_text())
            if record.get("run_id") not in recorded_ids:
                # A crash between writing record.json and appending the matrix ledger must not rerun a paid trial.
                if record.get("agent") != "claude-code" or record.get("dry_run") is not False:
                    return preflight_fail(f"unexpected rehearsal in {trial_dir.name}; select the measured output directory")
                existing_rows.append(record)
                recorded_ids.add(record["run_id"])
    completed_pairs = {(r.get("task_id"), r.get("arm")) for r in existing_rows}

    tracker = StoppingTracker(
        per_condition_token_cap=args.per_condition_token_cap,
        per_condition_usd_cap=args.per_condition_usd_cap,
        total_token_cap=args.total_token_cap,
        total_usd_cap=args.total_usd_cap,
    )

    standin_cost_usd = None
    if args.standin_cost_usd is not None:
        if args.standin_cost_usd.lower() == "null":
            standin_cost_usd = None
        else:
            standin_cost_usd = float(args.standin_cost_usd)
    elif args.standin_mode == "high_cost":
        standin_cost_usd = 100.0

    config = {
        "prereg_commit": prereg_sha,
        "runner_commit": driver.langspan_commit(),
        "stale_ref": args.stale_ref,
        "django_git": str(Path(args.django).resolve()),
        "python_exe": str(python_exe),
        "python_version": py_ver,
        "agent": args.agent,
        "agent_cli_version": cli_version,
        "model": args.model,
        "max_turns": args.max_turns,
        "langspan": str(Path(args.langspan).resolve()) if args.langspan else None,
        "langspan_sha256": langspan_sha,
        "time_limit_s": args.time_limit,
        "single_agent_time_limit_s": args.single_agent_time_limit,
        "repair_time_limit_s": args.repair_time_limit,
        "per_trial_token_cap": args.per_trial_token_cap,
        "per_trial_usd_cap": args.per_trial_usd_cap,
        "standin_mode": args.standin_mode,
        "standin_tokens": args.standin_tokens,
        "standin_cost_usd": standin_cost_usd,
        "keep_work": args.keep_work,
    }

    manifest = {
        "schema_version": SCHEMA_VERSION,
        "started_at": utc_now(),
        "prereg_commit": prereg_sha,
        "prereg_commit_timestamp": prereg_commit_timestamp(),
        "runner_commit": config["runner_commit"],
        "stale_commit": args.stale_ref,
        "python_version": py_ver,
        "agent": args.agent,
        "agent_cli_version": cli_version,
        "model": args.model if args.agent != "standin" else None,
        "max_turns": args.max_turns,
        "langspan_binary_sha256": langspan_sha,
        "ceilings": {
            "per_trial_tokens": args.per_trial_token_cap,
            "per_trial_usd": args.per_trial_usd_cap,
            "per_condition_tokens": args.per_condition_token_cap,
            "per_condition_usd": args.per_condition_usd_cap,
            "total_tokens": args.total_token_cap,
            "total_usd": args.total_usd_cap,
        },
        "scheduled_trials": len(schedule),
        "schedule": [
            {
                "task_index": s["task_index"],
                "task_id": s["task_id"],
                "arm": s["arm"],
                "arm_order": s["arm_order"],
            }
            for s in schedule
        ],
    }
    manifest["time_limits_s"] = [args.time_limit, args.single_agent_time_limit, args.repair_time_limit]
    if existing_rows:
        try:
            previous = json.loads((out_dir / "manifest.json").read_text())
        except (OSError, ValueError) as exc:
            return preflight_fail(f"cannot verify the original run manifest: {exc}")
        for key, value in manifest.items():
            if key not in ("started_at", "scheduled_trials", "schedule") and previous.get(key) != value:
                return preflight_fail(f"cannot resume with changed {key}")
        manifest["started_at"] = previous["started_at"]
        resume_boundaries = previous.get("resumed_after", [])
        manifest["resumed_after"] = list(resume_boundaries)
        scheduled = {(s["task_id"], s["arm"]): s for s in schedule}
        if len(completed_pairs) != len(existing_rows):
            return preflight_fail("duplicate completed trials in attempts.jsonl")
        for row in existing_rows:
            item = scheduled.get((row.get("task_id"), row.get("arm")))
            if item is None:
                return preflight_fail("an existing trial is outside the requested schedule")
            expected = {
                "agent": "claude-code" if args.agent == "claude" else args.agent,
                "dry_run": args.agent == "standin",
                "base_commit": item["task"]["base_commit"],
                "arm_order": item["arm_order"],
            }
            for key in ("model", "runner_commit", "prereg_commit", "stale_commit",
                        "agent_cli_version", "python_version", "langspan_binary_sha256"):
                expected[key] = manifest[key]
            for key, value in expected.items():
                if key not in row or row[key] != value:
                    return preflight_fail(f"attempts.jsonl contains a different {key}")
            tracker.record_spend(row)
            if row["run_id"] in resume_boundaries:
                tracker.auth_streak = tracker.infra_streak = 0
        if args.resume_after_outage:
            stop = tracker.check_global_stop()
            if not stop or stop[0] not in (EXIT_INFRA_STOP, EXIT_AUTH_STOP):
                return preflight_fail("no recorded outage to resume after")
            manifest["resumed_after"].append(existing_rows[-1]["run_id"])
            tracker.auth_streak = tracker.infra_streak = 0

    # Verify unmodified Django bases before the first live agent trial (2 Dec 2026 amendment).
    should_verify_bases = args.verify_bases or (args.agent == "claude" and not existing_rows and not args.skip_base_check)
    if should_verify_bases:
        bases_ok, base_rows = verify_unmodified_bases(args.django, python_exe, tasks, out_dir)
        if not bases_ok:
            failed = [r["base_commit"][:12] for r in base_rows if not r["passed"]]
            return preflight_fail(
                f"unmodified Django base check failed for base commit(s) {', '.join(failed)}; "
                f"see {out_dir / 'preflight-bases.jsonl'}"
            )

    if args.plan_only:
        print(json.dumps(manifest, indent=2))
        return EXIT_OK

    for recovered in existing_rows[ledger_size:]:
        append_attempt_jsonl(attempts_path, recovered)
    _write_json_0600(out_dir / "manifest.json", manifest)

    # 6. Execute scheduled trials one at a time, checking stopping rules BEFORE every launch.
    executed = 0
    skipped_resumed = 0
    skipped_arm_budget = 0
    stop_code = EXIT_OK
    stop_status = "completed"
    stop_reason = None

    for item in schedule:
        pair = (item["task_id"], item["arm"])
        if pair in completed_pairs:
            skipped_resumed += 1
            continue

        global_stop = tracker.check_global_stop()
        if global_stop is not None:
            stop_code, stop_status, stop_reason = global_stop
            break

        arm_cap = tracker.check_arm_budget(item["arm"])
        if arm_cap is not None:
            skipped_arm_budget += 1
            continue

        trial_config = dict(config, launch_usd=tracker.trial_usd_allowance(item["arm"], args.per_trial_usd_cap))
        record = run_trial(item, trial_config, out_dir)
        append_attempt_jsonl(attempts_path, record)
        completed_pairs.add(pair)
        tracker.record_spend(record, count_streak=True)
        executed += 1

        if record["status"] == "interrupted":
            stop_code, stop_status, stop_reason = 130, "interrupted", "operator interrupted the trial"
            break

        # Re-check global consecutive-failure stop immediately after recording the trial.
        post_stop = tracker.check_global_stop()
        if post_stop is not None and (post_stop[0] in (EXIT_INFRA_STOP, EXIT_AUTH_STOP)
                                      or post_stop[1] == "stopped_unknown_usage"):
            stop_code, stop_status, stop_reason = post_stop
            break

    if stop_code == EXIT_OK and skipped_arm_budget > 0:
        stop_code = EXIT_BUDGET_STOP
        stop_status = "stopped_budget"
        stop_reason = (
            f"skipped {skipped_arm_budget} trial(s) because per-condition budget ceiling was reached: "
            + "; ".join(tracker.capped_arms.values())
        )

    run_summary = {
        "schema_version": SCHEMA_VERSION,
        "status": stop_status,
        "stop_reason": stop_reason,
        "exit_code": stop_code,
        "finished_at": utc_now(),
        "scheduled_trials": len(schedule),
        "executed_this_run": executed,
        "skipped_resumed": skipped_resumed,
        "skipped_arm_budget": skipped_arm_budget,
        "total_completed_pairs": len(completed_pairs),
        "infra_streak": tracker.infra_streak,
        "auth_streak": tracker.auth_streak,
        "spend": tracker.spend_snapshot(),
    }
    _write_json_0600(summary_path, run_summary)
    print(json.dumps(run_summary, indent=2))
    return stop_code


def cmd_summarize(args):
    target = Path(args.path or args.out_dir).resolve()
    if target.is_dir():
        attempts_path = target / "attempts.jsonl"
        out_dir = target
    else:
        attempts_path = target
        out_dir = target.parent
    if not attempts_path.is_file():
        print(json.dumps({"error": f"attempts.jsonl not found at {attempts_path}"}), file=sys.stderr)
        return EXIT_PREFLIGHT
    rows = load_attempts_jsonl(attempts_path)
    summary = summarize_attempts(rows, bootstrap_resamples=args.bootstrap_resamples)
    markdown = render_summary_markdown(summary)

    json_out = Path(args.json_out).resolve() if args.json_out else (out_dir / "summary.json")
    md_out = Path(args.md_out).resolve() if args.md_out else (out_dir / "summary.md")
    _write_json_0600(json_out, summary)
    _write_text_0600(md_out, markdown)
    if args.format == "markdown":
        sys.stdout.write(markdown)
    else:
        print(json.dumps(summary, indent=2))
    return EXIT_OK


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)

    p_run = sub.add_parser("run", help="run or resume the STALE Django 5-arm experiment")
    p_run.add_argument("--upstream", type=Path, help="local pinned STALE-bench Git repository")
    p_run.add_argument("--django", type=Path, required=True, help="local Django Git repository")
    p_run.add_argument("--out-dir", type=Path, required=True, help="output directory for attempts.jsonl and logs")
    p_run.add_argument("--python", help="pre-warmed Python interpreter (CPython 3.12.11 for live runs)")
    p_run.add_argument("--require-python-version", help="override required Python version string")
    p_run.add_argument("--verify-deps", action="store_true", help="require asgiref/sqlparse/tzdata import check")
    p_run.add_argument("--verify-bases", action="store_true", help="run unmodified Django base check before trials")
    p_run.add_argument("--skip-base-check", action="store_true", help="skip automatic live-run unmodified base check")
    p_run.add_argument("--langspan", type=Path, help="path to release langspan binary for the langspan arm")
    p_run.add_argument("--agent", default="standin", choices=("standin", "claude"))
    p_run.add_argument("--model", default=DEFAULT_MODEL, help=f"pinned Claude model (default {DEFAULT_MODEL})")
    p_run.add_argument("--max-turns", type=int, help="optional --max-turns cap passed to Claude Code")
    p_run.add_argument("--time-limit", type=float, default=DEFAULT_TIME_LIMIT_S)
    p_run.add_argument("--single-agent-time-limit", type=float, default=DEFAULT_SINGLE_AGENT_TIME_LIMIT_S)
    p_run.add_argument("--repair-time-limit", type=float, default=DEFAULT_REPAIR_TIME_LIMIT_S)
    p_run.add_argument("--per-trial-token-cap", type=int, default=PER_TRIAL_TOKEN_CAP)
    p_run.add_argument("--per-trial-usd-cap", type=float, default=PER_TRIAL_USD_CAP)
    p_run.add_argument("--per-condition-token-cap", type=int, default=PER_CONDITION_TOKEN_CAP)
    p_run.add_argument("--per-condition-usd-cap", type=float, default=PER_CONDITION_USD_CAP)
    p_run.add_argument("--total-token-cap", type=int, default=TOTAL_TOKEN_CAP)
    p_run.add_argument("--total-usd-cap", type=float, default=TOTAL_USD_CAP)
    p_run.add_argument("--tasks", nargs="+", help="optional subset of frozen task IDs")
    p_run.add_argument("--limit-tasks", type=int, help="run only the first N tasks")
    p_run.add_argument("--arms", nargs="+", choices=ARMS, help="optional subset of arms")
    p_run.add_argument("--resume-after-outage", action="store_true",
                       help="resume at the next unrun trial after repairing a recorded host or quota outage")
    p_run.add_argument("--plan-only", action="store_true", help="print manifest and schedule without executing")
    p_run.add_argument("--keep-work", action="store_true", help="retain per-trial temporary git checkouts")
    # Offline testing / standin options.
    p_run.add_argument("--standin-mode", default="pass", choices=STANDIN_MODES)
    p_run.add_argument("--standin-tokens", type=int, help="override standin token count per session")
    p_run.add_argument("--standin-cost-usd", help="override standin USD cost per session (or 'null')")
    p_run.add_argument("--stale-ref", default=STALE_PIN, help="Git ref in --upstream (must be pinned SHA for live runs)")
    p_run.add_argument("--tasks-json", type=Path, help="JSONL task catalog for offline synthetic tests")

    p_sum = sub.add_parser("summarize", help="summarize attempts.jsonl with statistics and decision rule")
    p_sum.add_argument("path", nargs="?", type=Path, help="path to out-dir or attempts.jsonl")
    p_sum.add_argument("--out-dir", type=Path, help="experiment directory containing attempts.jsonl")
    p_sum.add_argument("--json-out", type=Path, help="where to write summary.json")
    p_sum.add_argument("--md-out", type=Path, help="where to write summary.md")
    p_sum.add_argument("--format", default="json", choices=("json", "markdown"))
    p_sum.add_argument("--bootstrap-resamples", type=int, default=BOOTSTRAP_RESAMPLES)
    return parser


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv[:1] == ["_run-session"] and len(argv) == 2:
        return _run_guard_child_main(argv[1])
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command == "run" and args.agent == "claude":
        # Native measured sessions run on POSIX. The kernel releases the matrix lock on exit.
        import fcntl
        args.out_dir.mkdir(parents=True, mode=0o700, exist_ok=True)
        with (args.out_dir / ".matrix.lock").open("a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                print("a measured run is already using this output directory", file=sys.stderr)
                return EXIT_PREFLIGHT
            return cmd_run(args)
    if args.command == "run":
        return cmd_run(args)
    if args.command == "summarize":
        if args.path is None and args.out_dir is None:
            parser.error("summarize requires PATH or --out-dir")
        return cmd_summarize(args)
    return EXIT_PREFLIGHT


if __name__ == "__main__":
    sys.exit(main())
