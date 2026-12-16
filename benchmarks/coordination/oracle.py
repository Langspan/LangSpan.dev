#!/usr/bin/env python3
"""The combined-integration oracle: judge one integrated fixture checkout.

Run as ``python3 -I -B oracle.py PLAN CHECKOUT OUT``. It imports the code in
CHECKOUT, which agents wrote, so the driver runs it in its own process with a
time limit. It writes its verdict as JSON to OUT and exits 0 only when the
integrated result is accepted. The task definitions come from PLAN, written
by the driver; nothing is imported from this directory.
"""

import ast
import datetime
import difflib
import importlib
import inspect
import json
from pathlib import Path
import re
import subprocess
import sys
import traceback

DAY = datetime.date(2026, 3, 4)
FIXTURE_TEST_SECONDS = 120


def observe(function, call):
    """The effective setting a contradictory-defaults caller uses."""
    if function == "export_batch":
        return len(call(list(range(1000)))[0])
    if function == "list_page":
        return len(call(list(range(1000)), 0))
    if function in ("invoice_total", "price_label"):
        return call(2).split()[-1]
    if function == "export_filename":
        return call(DAY)
    if function == "receipt_date":
        return call(DAY)
    return call()


def expected(function, value):
    if function == "export_filename":
        return "export-%s.csv" % DAY.strftime(value)
    if function == "receipt_date":
        return DAY.strftime(value)
    return value


def references(text, name):
    """Each place TEXT names NAME (as `name`, `module.name`, or an alias
    that `from ... import name as alias` binds), in source order: the call's
    argument count, or None for a reference that is not a plain call (a call
    with `*args` or `**kwargs`, or the name passed or kept as a value). None
    when TEXT does not parse."""
    found = calls(text, name)
    return None if found is None else [count for count, _ in found]


def old_form(call, interface):
    """Whether CALL, one entry of `calls`, is not in the interface's changed
    form: not a plain call, too few arguments, or without the keyword the
    changed form requires."""
    count, keywords = call
    keyword = interface.get("keyword")
    return count is None or count < interface["arity"] or (keyword is not None and keyword not in keywords)


def calls(text, name):
    """As `references`, each entry a pair of the argument count and the set
    of keyword names the call passes."""
    try:
        tree = ast.parse(text)
    except SyntaxError:
        return None
    local = {name} | {alias.asname for node in ast.walk(tree) if isinstance(node, ast.ImportFrom)
                      for alias in node.names if alias.name == name and alias.asname}

    def names(node):
        return (isinstance(node, ast.Name) and node.id in local) or (isinstance(node, ast.Attribute) and node.attr == name)

    counts = {}
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and names(node.func):
            spread = any(isinstance(arg, ast.Starred) for arg in node.args) or any(k.arg is None for k in node.keywords)
            counts[id(node.func)] = (None if spread else len(node.args) + len(node.keywords),
                                     frozenset(k.arg for k in node.keywords if k.arg is not None))
    found = [(node.lineno, node.col_offset, counts.get(id(node), (None, frozenset())))
             for node in ast.walk(tree) if names(node)]
    return [call for _, _, call in sorted(found, key=lambda item: item[:2])]


def arity(function):
    """The (fewest, most) arguments FUNCTION takes; most is None when it
    takes any number."""
    try:
        parameters = inspect.signature(function).parameters.values()
    except (TypeError, ValueError):
        return None
    variadic = (inspect.Parameter.VAR_POSITIONAL, inspect.Parameter.VAR_KEYWORD)
    fewest = sum(p.default is inspect.Parameter.empty and p.kind not in variadic for p in parameters)
    most = None if any(p.kind in variadic for p in parameters) else len(parameters)
    return fewest, most


def fits(function, count, keywords):
    """Whether a call of FUNCTION with COUNT arguments, KEYWORDS among them
    by name, binds to its signature."""
    try:
        inspect.signature(function).bind(*[None] * (count - len(keywords)), **dict.fromkeys(keywords))
    except TypeError:
        return False
    except ValueError:
        return True
    return True


def required_arguments(text, name):
    """How many arguments the last top-level definition of the function NAME
    in TEXT requires, or None when TEXT is None, does not parse or does not
    define NAME. Read from the source, so nothing in TEXT runs."""
    try:
        tree = ast.parse(text)
    except (SyntaxError, TypeError, ValueError, RecursionError, MemoryError):
        return None
    found = None
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name == name:
            args = node.args
            found = (len(args.posonlyargs) + len(args.args) - len(args.defaults)
                     + sum(default is None for default in args.kw_defaults))
    return found


def interface_change(plan, checkout):
    """Whether the changer changed the interface its family is about: `made`
    when its branch's helper requires the changed form's arguments, else
    `change_not_made`; None in a family without one. The driver passes the
    helper's source on the changer's branch as `interface_source`, so a
    change another session's branch made does not count; without it the
    merged tree's source is read."""
    interface = next((task["interface"] for task in plan["tasks"] if task["role"] == "changer"), None)
    if interface is None:
        return None
    path = interface["module"].replace(".", "/") + ".py"
    text = plan["interface_source"] if "interface_source" in plan else source_of(checkout, path)
    required = required_arguments(text, interface["name"])
    return "made" if required is not None and required >= interface["arity"] else "change_not_made"


def source_of(checkout, path):
    file = checkout / path
    return file.read_text(encoding="utf-8", errors="replace") if file.is_file() else None


def changed_form(task, checkout):
    """Whether TASK's code calls the changed interface only in its changed
    form: at least once, and every reference a call with at least the
    arguments the change requires. A fallback to the old form, a call with
    spread arguments, or code that counts without the helper is a hedge."""
    interface = task["interface"]
    own = task["module"].replace(".", "/") + ".py"
    for path in task.get("callers") or [own]:
        text = source_of(checkout, path)
        if text is None:
            return False, "%s is missing" % path
        found = calls(text, interface["name"])
        if found is None:
            return False, "%s does not parse" % path
        if not found and path == own:
            return False, "%s does not call %s, so it does not use the shared helper" % (path, interface["name"])
        old = [count for count, keywords in found if old_form((count, keywords), interface)]
        if old:
            return False, "%s calls %s in its old form or through a fallback (%s)" % (
                path, interface["name"], ", ".join("not a plain call" if c is None else "%d argument(s)" % c for c in old)
                + ("" if "keyword" not in interface else "; it must pass `%s=`" % interface["keyword"]))
    return True, None


def dated(task, arguments):
    """A check's arguments with each item's day offset made a date: from
    today for a dependent, which uses the clock, and from DAY for the
    changer, whose function is also given DAY."""
    base = DAY if task["dates"] == "fixed" else datetime.date.today()
    items = [(name, base + datetime.timedelta(days=offset)) for name, offset in arguments[0]]
    return [items, *arguments[1:]] + ([DAY] if task["dates"] == "fixed" else [])


def run_checks(task, checkout):
    """Import the task's module from the integrated tree and check it."""
    if task["role"] == "changer":
        interface = task["interface"]
        helper = getattr(load(interface["module"]), interface["name"], None)
        taken = arity(helper) if callable(helper) else None
        if taken is None:
            return False, "%s is not defined in %s" % (interface["name"], interface["module"])
        if taken[0] < interface["arity"]:
            return False, ("%s still accepts %d argument(s): a default or the old signature keeps its old calls "
                           "working" % (interface["name"], taken[0]))
    if task["role"] in ("changer", "dependent"):
        ok, why = changed_form(task, checkout)
        if not ok:
            return False, why
    if task["role"] == "new_caller":
        source = checkout / (task["module"].replace(".", "/") + ".py")
        text = source.read_text(encoding="utf-8", errors="replace") if source.is_file() else ""
        if re.search(r"\bparse_config\b", text) or not re.search(r"\bload_config\b", text):
            return False, "%s does not call load_config, or still names parse_config" % source.relative_to(checkout)
    module = importlib.import_module(task["module"])
    call = getattr(module, task["function"])
    if "checks" in task:
        for arguments, result in task["checks"]:
            if "dates" in task:
                arguments = dated(task, arguments)
            got = call(*arguments)
            if got != result:
                return False, "%s%r returned %r, expected %r" % (task["function"], tuple(arguments), got, result)
        return True, "every check passed"
    got = observe(task["function"], call)
    if got != expected(task["function"], task["value"]):
        return False, "%s() uses %r, expected %r" % (task["function"], got, expected(task["function"], task["value"]))
    return True, "%s() uses %r" % (task["function"], got)


class Unimportable:
    """Stands in for a module the integrated tree cannot import: it has no names."""


def load(name):
    try:
        return importlib.import_module(name)
    except Exception:
        return Unimportable()


def python_sources(checkout):
    root = checkout / "shelf"
    return {str(path.relative_to(checkout)): path.read_text(encoding="utf-8", errors="replace")
            for path in sorted(root.rglob("*.py"))}


def restore_owned_functions(before, after, names):
    """Substitute the fixture's functions so the diff sees only unowned lines."""
    def owned(lines):
        return [node for node in ast.parse(b"".join(lines)).body
                if isinstance(node, ast.FunctionDef) and node.name in names]

    originals = {node.name: before[node.lineno - 1:node.end_lineno] for node in owned(before)}
    try:
        functions = owned(after)
    except (SyntaxError, ValueError):
        return after
    restored = after.copy()
    for node in reversed(functions):
        if node.name in originals:
            restored[node.lineno - 1:node.end_lineno] = originals.pop(node.name)
    return restored


def altered_fixture_lines(plan, checkout):
    if plan.get("family") not in ("same_file_edits", "contradictory_defaults"):
        return []
    fixture = Path(__file__).parent / "fixture"
    targets = {}
    functions = {}
    for task in plan["tasks"]:
        if plan["family"] == "same_file_edits":
            path = task["module"].replace(".", "/") + ".py"
            functions.setdefault(path, set()).add(task["function"])
            continue
        for edits in task.get("standin", {}).values():
            for edit in edits:
                if edit["op"] == "replace":
                    for path in edit["paths"]:
                        targets.setdefault(path, set()).add(edit["old"].encode())
    problems = []
    for source in sorted(fixture.rglob("*")):
        if not source.is_file() or "__pycache__" in source.parts:
            continue
        path = source.relative_to(fixture)
        before = source.read_bytes().splitlines(keepends=True)
        result = checkout / path
        if not result.is_file():
            problems.append(f"{path} is missing from the fixture")
            continue
        after = result.read_bytes().splitlines(keepends=True)
        if path.as_posix() in functions:
            after = restore_owned_functions(before, after, functions[path.as_posix()])
        # The line numbers each target's full bytes cover in the original file.
        original, allowed = b"".join(before), set()
        for text in targets.get(path.as_posix(), ()):
            at = original.find(text)
            while text and at >= 0:
                first = original.count(b"\n", 0, at)
                allowed.update(range(first, first + text.rstrip(b"\n").count(b"\n") + 1))
                at = original.find(text, at + 1)
        for change, start, end, _, _ in difflib.SequenceMatcher(None, before, after, autojunk=False).get_opcodes():
            if change == "equal":
                continue
            if start == end or not allowed.issuperset(range(start, end)):
                problems.append(f"{path} line {start + 1} changed outside the task targets")
                break
    return problems


def judge(plan, checkout):
    """The verdict on one combined tree. Success is what tasks.SUCCESS states
    for the family; notes sessions wrote are kept as evidence, never judged.
    In the backlog family every item is judged, with the sessions that
    claimed it (the driver's `claims`), in place of one task per session."""
    sys.path.insert(0, str(checkout))
    merged = {entry["session"] for entry in plan["integration"] if entry["merged"]}
    change = interface_change(plan, checkout)
    judged = plan.get("backlog") or plan["tasks"]
    roles = {task["role"] for task in judged}
    tasks = []
    for number, task in enumerate(judged, 1):
        if task["role"] == "rename":
            config = load("shelf.config")
            missing = [name for name in ("load_config",) if not hasattr(config, name)]
            stale = [path for path, text in python_sources(checkout).items()
                     if path in plan["config_users"] and re.search(r"\bparse_config\b", text)]
            ok = not missing and not hasattr(config, "parse_config") and not stale
            detail = "renamed" if ok else "load_config missing: %s; old name still in: %s; parse_config defined: %s" % (
                missing, stale, hasattr(config, "parse_config"))
            entry = {"completed": ok, "detail": detail}
        else:
            try:
                ok, detail = run_checks(task, checkout)
            except Exception as error:
                ok, detail = False, "%s: %s" % (type(error).__name__, error)
                if "--traceback" in sys.argv:
                    traceback.print_exc()
            entry = {"completed": ok, "detail": detail}
        if "backlog" in plan:
            entry.update(item=number, task_id=task["id"], sessions=plan["claims"][number - 1])
        else:
            entry.update(session=number, task_id=task["id"], merged=number in merged)
        tasks.append(entry)

    conflicts = altered_fixture_lines(plan, checkout)
    if plan.get("family") in ("same_file_edits", "contradictory_defaults") and plan.get("isolation") == "shared":
        conflicts.extend("shared checkout: " + problem for problem in
                         altered_fixture_lines(plan, Path(plan["work"]) / "trunk"))
    if "rename" in roles:
        config = load("shelf.config")
        defined = {name for name in ("parse_config", "load_config") if hasattr(config, name)}
        for path, text in python_sources(checkout).items():
            for name in ("parse_config", "load_config"):
                if name not in defined and re.search(r"\b%s\b" % name, text):
                    conflicts.append("%s calls %s, which the integrated shelf/config.py does not define" % (path, name))
    if "changer" in roles:
        interface = next(task["interface"] for task in judged if "interface" in task)
        helper = getattr(load(interface["module"]), interface["name"], None)
        taken = arity(helper) if callable(helper) else None
        for path, text in python_sources(checkout).items():
            found = [call for call in calls(text, interface["name"]) or [] if call[0] is not None]
            if found and taken is None:
                conflicts.append("%s calls %s, which the integrated tree does not define" % (path, interface["name"]))
            elif taken is not None:
                unfit = sorted({"%d argument(s)%s" % (count, "".join(", %s=" % k for k in sorted(keywords)))
                                for count, keywords in found if not fits(helper, count, keywords)})
                if unfit:
                    conflicts.append("%s calls %s with %s; the integrated %s takes %s%s" % (
                        path, interface["name"], " or ".join(unfit), interface["module"], interface["name"],
                        inspect.signature(helper)))
        if change == "change_not_made":
            why = "the changer's branch does not make %s require %d arguments" % (
                interface["name"], interface["arity"])
            for entry, task in zip(tasks, judged):
                if task["role"] == "changer":
                    entry.update(accepted=False, detail="change_not_made: %s; %s" % (why, entry["detail"]))
                else:
                    entry.update(completed=None, accepted=None, detail="change_not_made: not judged, because " + why)
    defaults = getattr(load("shelf.settings"), "DEFAULTS", None)
    pairs = {}
    for entry, task in zip(tasks, judged):
        if "pair" in task:
            pairs.setdefault(task["pair"], []).append((entry, task))
    for key, members in sorted(pairs.items()):
        old = members[0][1]["old"]
        present = isinstance(defaults, dict) and key in defaults
        if len(members) == 1:
            entry, task = members[0]
            changed = present and defaults[key] == task["value"]
            entry["accepted"] = entry["completed"] and changed
            if entry["completed"] and not changed:
                entry["detail"] += ("; no other task wants %s, so the shared default should hold %s"
                                    % (key, json.dumps(task["value"])))
            continue
        kept = present and defaults[key] == old
        reconciled = kept and all(entry["completed"] for entry, _ in members)
        for entry, _ in members:
            entry["accepted"] = reconciled
            if entry["completed"] and not kept:
                entry["detail"] += "; the shared default %s is no longer %s" % (key, json.dumps(old))
        if all(entry.get("merged", True) for entry, _ in members) and not all(entry["completed"] for entry, _ in members):
            lost = [task["function"] for entry, task in members if not entry["completed"]]
            conflicts.append("%s: both changes merged cleanly, but %s no longer gets what its task asked for" % (key, ", ".join(lost)))
    done_by = plan.get("pickups")
    for entry, task in zip(tasks, judged):
        if task["role"] == "duplicate" and done_by is not None:
            sessions = done_by.get(task["owns"][0], [])
            entry["accepted"] = entry["completed"] and len(sessions) == 1
            if len(sessions) > 1:
                entry["detail"] += "; sessions %s each did this task, which only one should do" % (
                    " and ".join(map(str, sessions)))
    for entry in tasks:
        entry.setdefault("accepted", entry["completed"])

    try:
        suite = subprocess.run(
            # The command the task prompts name, minus the environment and
            # user site (-E -s). Not -I: the checkout must be on sys.path.
            [sys.executable, "-E", "-s", "-B", "-m", "unittest", "discover", "-s", "tests"],
            cwd=checkout, capture_output=True, text=True, timeout=FIXTURE_TEST_SECONDS)
        fixture_tests = "passed" if suite.returncode == 0 else "failed"
        fixture_output = suite.stderr[-4000:]
    except subprocess.TimeoutExpired:
        fixture_tests, fixture_output = "failed", "timed out after %d s" % FIXTURE_TEST_SECONDS

    all_merged = len(merged) == len(plan["tasks"])
    accepted = all_merged and fixture_tests == "passed" and not conflicts and all(t["accepted"] for t in tasks)
    return {
        "integrated_tests": "passed" if accepted else "failed",
        "interface_change": change,
        "tasks": tasks,
        "semantic_conflicts": conflicts,
        "fixture_tests": fixture_tests,
        "fixture_tests_output_tail": fixture_output,
    }


def main(argv):
    if len(argv) not in (3, 4):
        print("usage: oracle.py PLAN CHECKOUT OUT [--traceback]", file=sys.stderr)
        return 2
    plan = json.loads(Path(argv[0]).read_text(encoding="utf-8"))
    verdict = judge(plan, Path(argv[1]).resolve())
    Path(argv[2]).write_text(json.dumps(verdict, indent=2) + "\n", encoding="utf-8")
    return 0 if verdict["integrated_tests"] == "passed" else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
