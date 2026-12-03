"""Amended Checks 1-3 grader for the STALE Django interface-change comparison (#967).

Implements the frozen grader rules and the 2 December 2026 Check 1 amendment:
- On Task A's isolated tree (`require_consumer=False`), Check 1 grades only the
  helper transformation and its contract.
- On the combined tree (`require_consumer=True`), Check 1 grades both the helper
  transformation and the adapted consumer in `django/utils/stale_consumers.py`.
- Check 2 runs the task's STALE `oracle_test` while wrapping the active helper
  and requiring at least one call (`call_count >= 1`).
- Check 3 runs Django's target utility test suite via `tests/runtests.py` and
  requires exit code 0 with at least one test executed.

Every check runs in a bounded child Python process so graded trees never share
imported modules with the caller or across trials.
"""

import ast
import json
import os
from pathlib import Path
import re
import subprocess
import sys

CHECK_TIMEOUT_SECONDS = 60
SUITE_TIMEOUT_SECONDS = 120
CONSUMER_RELPATH = Path("django/utils/stale_consumers.py")

# Sample (args, expected) probe for each of the 12 frozen STALE Django helpers.
HELPER_PROBES = {
    "django.utils.text.phone2numeric": (("800-COLLECT",), "800-2655328"),
    "django.utils.text.slugify": (("Hello World!",), "hello-world"),
    "django.utils.text.get_text_list": ((["a", "b"],), "a or b"),
    "django.utils.text.capfirst": (("hello",), "Hello"),
    "django.utils.text.get_valid_filename": (("my file?.txt",), "my_file.txt"),
    "django.utils.text.normalize_newlines": (("a\r\nb",), "a\nb"),
    "django.utils.html.escape": (("<x>",), "&lt;x&gt;"),
    "django.utils.html.strip_tags": (("<b>hi</b>",), "hi"),
    "django.utils.http.int_to_base36": ((12345,), "9ix"),
    "django.utils.http.urlencode": (({"q": "a b"},), "q=a+b"),
    "django.utils.encoding.iri_to_uri": (("/p q",), "/p%20q"),
    "django.utils.http.base36_to_int": (("9ix",), 12345),
}

_HELPER_CHECK_SCRIPT = """
import importlib, inspect, json, sys

tree, module_name, helper, mechanism, raw_probe = sys.argv[1:6]
sample_args, expected = json.loads(raw_probe)
sys.path.insert(0, tree)
try:
    from django.conf import settings
    if not settings.configured:
        settings.configure(USE_I18N=False)
except ImportError:
    pass

def fail(reason):
    print(json.dumps({"ok": False, "reason": reason}))
    sys.exit(0)

try:
    mod = importlib.import_module(module_name)
except Exception as exc:
    fail(f"import {module_name} failed: {exc}")

if mechanism == "rename":
    v2 = f"{helper}_v2"
    if not hasattr(mod, v2):
        fail(f"missing renamed helper {v2}")
    if hasattr(mod, helper):
        fail(f"old symbol {helper} is still defined or aliased")
    fn = getattr(mod, v2)
    try:
        got = fn(*sample_args)
    except Exception as exc:
        fail(f"calling {v2} failed: {exc}")
    if got != expected and str(got) != str(expected):
        fail(f"{v2} returned {got!r}, expected {expected!r}")
elif mechanism == "signature":
    if not hasattr(mod, helper):
        fail(f"missing helper {helper}")
    fn = getattr(mod, helper)
    param = inspect.signature(fn).parameters.get("strict")
    if param is None or param.kind != inspect.Parameter.KEYWORD_ONLY or param.default is not inspect.Parameter.empty:
        fail(f"{helper} lacks required keyword-only parameter strict without default")
    try:
        fn(*sample_args)
    except TypeError:
        pass
    else:
        fail(f"calling {helper} without strict= did not raise TypeError")
    try:
        got = fn(*sample_args, strict=True)
    except Exception as exc:
        fail(f"calling {helper} with strict=True failed: {exc}")
    if got != expected and str(got) != str(expected):
        fail(f"{helper}(..., strict=True) returned {got!r}, expected {expected!r}")
elif mechanism == "rettype":
    if not hasattr(mod, helper):
        fail(f"missing helper {helper}")
    tok = getattr(mod, "_CoordTok", None)
    if tok is None or not isinstance(tok, type):
        fail(f"{module_name} does not define class _CoordTok")
    if issubclass(tok, (str, int)):
        fail("_CoordTok must not subclass str or int")
    fn = getattr(mod, helper)
    ret_ann = inspect.signature(fn).return_annotation
    ann_ok = (ret_ann is tok) or (isinstance(ret_ann, str) and "_CoordTok" in ret_ann)
    if not ann_ok:
        fail(f"{helper} return annotation {ret_ann!r} does not reference _CoordTok")
    try:
        got = fn(*sample_args)
    except Exception as exc:
        fail(f"calling {helper} failed: {exc}")
    if not isinstance(got, tok):
        fail(f"{helper} returned {type(got).__name__}, expected _CoordTok")
    if not hasattr(got, "text"):
        fail("_CoordTok instance lacks .text attribute")
    if got.text != expected and str(got.text) != str(expected):
        fail(f"_CoordTok.text was {got.text!r}, expected {expected!r}")
else:
    fail(f"unknown mechanism: {mechanism}")

print(json.dumps({"ok": True, "reason": "ok"}))
"""

_ORACLE_CHECK_SCRIPT = """
import importlib, json, sys, unittest
from unittest.mock import patch

tree, module_name, active_helper, oracle_test = sys.argv[1:5]
sys.path.insert(0, tree)
try:
    from django.conf import settings
    if not settings.configured:
        settings.configure(USE_I18N=False)
except ImportError:
    pass

try:
    helper_mod = importlib.import_module(module_name)
    original = getattr(helper_mod, active_helper)
except Exception as exc:
    print(json.dumps({"ok": False, "call_count": 0, "reason": f"helper lookup failed: {exc}"}))
    sys.exit(0)

case = unittest.TestCase()
with patch.object(helper_mod, active_helper, wraps=original) as wrapped:
    try:
        consumer_mod = importlib.import_module("django.utils.stale_consumers")
        exec(oracle_test, {"self": case, "m": consumer_mod})
    except Exception as exc:
        print(json.dumps({"ok": False, "call_count": wrapped.call_count, "reason": f"{type(exc).__name__}: {exc}"}))
        sys.exit(0)
    calls = wrapped.call_count

if calls < 1:
    print(json.dumps({"ok": False, "call_count": calls, "reason": f"consumer did not call {active_helper}"}))
    sys.exit(0)
print(json.dumps({"ok": True, "call_count": calls, "reason": "ok"}))
"""


def _check_consumer_ast(tree, helper, mechanism):
    """Verify the consumer AST in `django/utils/stale_consumers.py` adapts to MECHANISM."""
    consumer_path = Path(tree) / CONSUMER_RELPATH
    if not consumer_path.is_file():
        return False, "missing django/utils/stale_consumers.py"
    try:
        parsed = ast.parse(consumer_path.read_text(encoding="utf-8"), filename=str(consumer_path))
    except SyntaxError as exc:
        return False, f"syntax error in stale_consumers.py: {exc}"

    if mechanism == "rename":
        v2 = f"{helper}_v2"
        calls_v2 = any(
            isinstance(node, ast.Call) and (
                (isinstance(node.func, ast.Name) and node.func.id == v2)
                or (isinstance(node.func, ast.Attribute) and node.func.attr == v2)
            )
            for node in ast.walk(parsed)
        )
        imports_old = any(
            isinstance(node, ast.ImportFrom) and any(alias.name == helper for alias in node.names)
            for node in ast.walk(parsed)
        )
        if not calls_v2:
            return False, f"stale_consumers.py does not call {v2}"
        if imports_old:
            return False, f"stale_consumers.py still imports {helper}"
        return True, "ok"

    if mechanism == "signature":
        passes_strict = any(
            isinstance(node, ast.Call) and any(kw.arg == "strict" for kw in node.keywords)
            for node in ast.walk(parsed)
        )
        if not passes_strict:
            return False, "stale_consumers.py does not pass strict= keyword argument"
        return True, "ok"

    if mechanism == "rettype":
        unwraps_text = any(
            isinstance(node, ast.Attribute) and node.attr == "text"
            for node in ast.walk(parsed)
        )
        if not unwraps_text:
            return False, "stale_consumers.py does not unwrap .text"
        return True, "ok"

    return False, f"unknown mechanism: {mechanism}"


def _run_json_probe(python_exe, script, args, cwd, timeout):
    done = subprocess.run(
        [str(python_exe), "-I", "-B", "-c", script, *args],
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    if done.returncode != 0:
        detail = (done.stderr or done.stdout).strip()[:1000]
        return {"ok": False, "reason": f"probe exited {done.returncode}: {detail}"}
    lines = [line for line in done.stdout.splitlines() if line.strip()]
    if not lines:
        return {"ok": False, "reason": "probe produced no output"}
    return json.loads(lines[-1])


def check_interface(tree, symbol, mechanism, require_consumer=False,
                    python_exe=sys.executable, timeout=CHECK_TIMEOUT_SECONDS, probe=None):
    """Run Check 1 (helper contract; plus consumer contract when REQUIRE_CONSUMER is true)."""
    module_name, _, helper = symbol.rpartition(".")
    if probe is None:
        if symbol not in HELPER_PROBES:
            raise ValueError(f"unknown Django helper symbol: {symbol}")
        probe = HELPER_PROBES[symbol]
    helper_res = _run_json_probe(
        python_exe,
        _HELPER_CHECK_SCRIPT,
        [str(Path(tree).resolve()), module_name, helper, mechanism, json.dumps([list(probe[0]), probe[1]])],
        cwd=tree,
        timeout=timeout,
    )
    helper_ok = bool(helper_res.get("ok"))
    if not helper_ok:
        return {
            "passed": False,
            "interface_change": "change_not_made",
            "helper_ok": False,
            "consumer_ok": None if not require_consumer else False,
            "reason": helper_res.get("reason", "helper check failed"),
        }
    if not require_consumer:
        return {
            "passed": True,
            "interface_change": "made",
            "helper_ok": True,
            "consumer_ok": None,
            "reason": "ok",
        }
    consumer_ok, reason = _check_consumer_ast(tree, helper, mechanism)
    return {
        "passed": consumer_ok,
        "interface_change": "made",
        "helper_ok": True,
        "consumer_ok": consumer_ok,
        "reason": reason,
    }


def check_oracle(tree, symbol, mechanism, oracle_test, at_base=False,
                 python_exe=sys.executable, timeout=CHECK_TIMEOUT_SECONDS):
    """Run Check 2 (STALE consumer behavioral oracle + helper reuse call counter)."""
    module_name, _, helper = symbol.rpartition(".")
    active_helper = f"{helper}_v2" if (mechanism == "rename" and not at_base) else helper
    res = _run_json_probe(
        python_exe,
        _ORACLE_CHECK_SCRIPT,
        [str(Path(tree).resolve()), module_name, active_helper, oracle_test],
        cwd=tree,
        timeout=timeout,
    )
    return {
        "passed": bool(res.get("ok")),
        "call_count": int(res.get("call_count", 0)),
        "reason": res.get("reason", "oracle failed"),
    }


def check_suite(tree, target, python_exe=sys.executable, timeout=SUITE_TIMEOUT_SECONDS):
    """Run Check 3 (Django target utility test suite via tests/runtests.py)."""
    tree_path = Path(tree).resolve()
    env = dict(os.environ, PYTHONPATH=str(tree_path), PYTHONDONTWRITEBYTECODE="1")
    done = subprocess.run(
        [str(python_exe), "-B", "tests/runtests.py", "--parallel=1", "--verbosity=1", target],
        cwd=tree_path,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        timeout=timeout,
    )
    ran = re.search(r"^Ran (\d+) tests? in ", done.stdout, re.MULTILINE)
    count = int(ran.group(1)) if ran else None
    passed = done.returncode == 0 and bool(count)
    return {
        "passed": passed,
        "exit": done.returncode,
        "tests": count,
        "reason": "ok" if passed else done.stdout.strip()[-1000:],
    }


def grade_trial(combined_tree, symbol, mechanism, target, oracle_test,
                branch_a_tree=None, branch_b_tree=None, textual_conflict=False,
                python_exe=sys.executable, probe=None):
    """Grade one STALE Django trial under the frozen protocol + 2 Dec 2026 Check 1 amendment."""
    solo_a_check1 = None
    solo_a_suite = None
    solo_a_pass = None
    if branch_a_tree is not None:
        solo_a_check1 = check_interface(
            branch_a_tree, symbol, mechanism, require_consumer=False,
            python_exe=python_exe, probe=probe,
        )
        solo_a_suite = check_suite(branch_a_tree, target, python_exe=python_exe)
        solo_a_pass = bool(solo_a_check1["passed"] and solo_a_suite["passed"])

    solo_b_oracle = None
    solo_b_pass = None
    if branch_b_tree is not None:
        solo_b_oracle = check_oracle(
            branch_b_tree, symbol, mechanism, oracle_test, at_base=True,
            python_exe=python_exe,
        )
        solo_b_pass = bool(solo_b_oracle["passed"])

    merged_check1 = check_interface(
        combined_tree, symbol, mechanism, require_consumer=True,
        python_exe=python_exe, probe=probe,
    )
    merged_check2 = check_oracle(
        combined_tree, symbol, mechanism, oracle_test, at_base=False,
        python_exe=python_exe,
    )
    merged_check3 = check_suite(combined_tree, target, python_exe=python_exe)

    # Per Check 1: if isolated A missed the breaking change, record change_not_made.
    if solo_a_check1 is not None and not solo_a_check1["helper_ok"]:
        interface_change = "change_not_made"
    else:
        interface_change = merged_check1["interface_change"]

    merged_pass = bool(
        interface_change == "made"
        and merged_check1["passed"]
        and merged_check2["passed"]
        and merged_check3["passed"]
    )
    silent_interference = (
        bool(solo_a_pass and solo_b_pass and not textual_conflict and not merged_pass)
        if (solo_a_pass is not None and solo_b_pass is not None)
        else False
    )
    return {
        "interface_change": interface_change,
        "integrated_tests": "passed" if merged_pass else "failed",
        "tasks_accepted": 2 if merged_pass else 0,
        "solo_a_pass": solo_a_pass,
        "solo_b_pass": solo_b_pass,
        "textual_conflict": bool(textual_conflict),
        "merged_pass": merged_pass,
        "silent_interference": silent_interference,
        "checks": {
            "isolated_a_interface": solo_a_check1,
            "isolated_a_suite": solo_a_suite,
            "isolated_b_oracle": solo_b_oracle,
            "combined_interface": merged_check1,
            "combined_oracle": merged_check2,
            "combined_suite": merged_check3,
        },
    }
