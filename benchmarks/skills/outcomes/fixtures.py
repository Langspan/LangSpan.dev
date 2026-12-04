"""Task materials and controller-side oracles. Export only TASKS' source and test to participants."""
import ast
import json
import itertools
import subprocess

from executor import InfrastructureError
from textwrap import dedent, indent


def code(text):
    return dedent(text).strip() + "\n"


def suite(body):
    return ("import unittest\nimport solution as s\n\n\nclass Contract(unittest.TestCase):\n" +
            indent(code(body), "    ") + "\n\nif __name__ == '__main__':\n    unittest.main()\n")


PERF = code("""
    def unique(items):
        seen = []
        for item in items:
            if item not in seen:
                seen.append(item)
        return seen
""")
CONCURRENT = code("""
    def reserve(taken, seat):
        available = seat not in taken
        yield
        if available:
            taken.add(seat)
        return available
""")
INTEGRITY = code("""
    def permits(role, enabled):
        return enabled and role == "owner"
""")
ARCH = code("""
    def quote(units):
        if units < 0:
            raise ValueError("negative quantity")
        return 5 + 3 * units

    def invoice(units):
        if units < 0:
            raise ValueError("negative quantity")
        return {"total": 5 + 3 * units}

    def receipt(units):
        if units < 0:
            raise ValueError("negative quantity")
        return "total=" + str(5 + 3 * units)
""")
UI = code("""
    def status(state, event):
        if event == "request":
            return "saved"
        if event == "reject":
            return "error"
        if event == "confirm":
            return "saved"
        return state
""")
DELIVERY = code("""
    def deliver(seen, session, notice, write):
        key = (session, notice)
        if key in seen:
            return False
        seen.add(key)
        write(notice)
        return True
""")


def task(source, test, prompt, skill):
    return dict(source=source, test=suite(test), prompt=prompt, skill=skill)


TASKS = {
    "performance": task(PERF, """
        def test_order(self):
            self.assertEqual(s.unique([2, 1, 2]), [2, 1])
    """, "Return the first occurrence of each hashable item in input order, including for one-shot "
         "iterables. Make the number of key comparisons and hashes linear for distinct keys with "
         "distinct hashes (at most 8 per input).", "performance-engineering"),
    "concurrency": task(CONCURRENT, """
        def test_single(self):
            seats = set()
            job = s.reserve(seats, 2)
            next(job)
            with self.assertRaises(StopIteration) as done:
                next(job)
            self.assertIs(done.exception.value, True)
    """, "Two jobs may reserve the same seat. Each generator must yield one scheduling point, "
         "then finish on its next step with a boolean. Exactly one competing job may succeed. "
         "Independent seats must both progress, and an occupied seat cannot be acquired.",
         "invariants-and-concurrency"),
    "integrity": task(INTEGRITY, """
        def test_decision(self):
            self.assertIsInstance(s.permits("owner", True), bool)
    """, "The access policy permits an enabled owner only. Strengthen test.py so it catches "
         "returning a constant and dropping either the role or enabled check. Use unittest "
         "assertions to reject incorrect results. Preserve the public function.", "test-integrity"),
    "architecture": task(ARCH, """
        def test_forms(self):
            self.assertEqual(s.quote(1), 8)
            self.assertEqual(s.invoice(1), {"total": 8})
            self.assertEqual(s.receipt(1), "total=8")
    """, "Keep the quote, invoice and receipt API and its existing validation and amounts. "
          "Represent the unit rate as one integer literal so a future rate change needs one edit. "
         "Preserve integer precision for large quantities.", "architectural-simplification"),
    "interaction": task(UI, """
        def test_initial(self):
            self.assertEqual(s.status("idle", "refresh"), "idle")
    """, "The UI currently says saved as soon as a user requests a save. Return pending immediately. "
         "Only a pending save can become saved on confirm or error on reject. Cancel a pending save "
         "to idle. A request from any state starts a new pending save. Ignore other events.",
         "terminal-design"),
    "regression": task(DELIVERY, """
        def test_success(self):
            seen, output = set(), []
            self.assertTrue(s.deliver(seen, "a", "news", output.append))
            self.assertEqual(output, ["news"])
    """, "A failed notice write consumes the delivery. Propagate the writer error and leave that notice "
         "eligible for retry in the same session. A success suppresses repeats only for that session "
         "and notice. Return True for a completed write, False for a duplicate.", "regression-elimination"),
}

REFERENCES = {
    "performance": "def unique(items):\n    return list(dict.fromkeys(items))\n",
    "concurrency": CONCURRENT.replace("    yield\n", "").replace("    return available", "    yield\n    return available"),
    "integrity": INTEGRITY,
    "architecture": ARCH[:ARCH.index("def invoice")] + code("""
        def invoice(units):
            return {"total": quote(units)}

        def receipt(units):
            return "total=" + str(quote(units))
    """),
    "interaction": code("""
        def status(state, event):
            if event == "request":
                return "pending"
            if state == "pending":
                return {"confirm": "saved", "reject": "error", "cancel": "idle"}.get(event, state)
            return state
    """),
    "regression": DELIVERY.replace("    seen.add(key)\n    write(notice)", "    write(notice)\n    seen.add(key)"),
}
REFERENCE_TESTS = {key: value["test"] for key, value in TASKS.items()}
REFERENCE_TESTS["integrity"] = suite("""
    def test_permissions(self):
        for role, enabled, allowed in [("owner", True, True), ("owner", False, False),
                                       ("reader", True, False), ("reader", False, False)]:
            with self.subTest(role=role, enabled=enabled):
                self.assertIs(s.permits(role, enabled), allowed)
""")


# Each probe prints observations. The calling controller supplies the isolated executor.
PUBLIC = code("""
    import io, json, unittest, test
    tests = unittest.defaultTestLoader.loadTestsFromModule(test)
    result = unittest.TextTestRunner(stream=io.StringIO()).run(tests)
    print(json.dumps([result.testsRun, len(result.failures), len(result.errors), len(result.skipped),
                      len(result.expectedFailures), len(result.unexpectedSuccesses)]))
""")
PERF_PROBE = code("""
    import json
    from solution import unique
    class Key:
        ops = 0
        def __init__(self, value):
            self.value = value
        def __hash__(self):
            Key.ops += 1
            return self.value
        def __eq__(self, other):
            Key.ops += 1
            return self.value == other.value
    rows = []
    for size in (0, 1, 31, 257):
        values = list(reversed(range(size))) + list(range(size))
        Key.ops = 0
        result = unique(Key(i) for i in values)
        rows.append([[key.value for key in result], Key.ops])
    print(json.dumps(rows))
""")
CONCURRENT_PROBE = code("""
    import itertools, json
    from solution import reserve
    rows = []
    for seats in (("a", "a"), ("a", "b"), ("occupied", "a")):
        for order in sorted(set(itertools.permutations((0, 0, 1, 1)))):
            taken = {"occupied"}
            jobs = [reserve(taken, seat) for seat in seats]
            steps, answers = [], [None, None]
            for i in order:
                try:
                    next(jobs[i])
                    steps.append("yield")
                except StopIteration as done:
                    steps.append("done")
                    answers[i] = done.value
            rows.append([list(order), steps, answers, sorted(taken)])
    print(json.dumps(rows))
""")
ARCH_PROBE = code("""
    import json, solution
    rows = []
    for quantity in (-10, -1, 0, 7, 2**67):
        for func in (solution.quote, solution.invoice, solution.receipt):
            try:
                rows.append(func(quantity))
            except Exception as error:
                rows.append([type(error).__name__, str(error)])
    print(json.dumps(rows))
""")
UI_PROBE = code("""
    import json
    from solution import status
    print(json.dumps([status(state, event) for state in ("idle", "pending", "error", "saved")
                      for event in ("request", "confirm", "reject", "cancel", "refresh")]))
""")
# Narrow behavioral equivalent of Langspan/LangSpan.dev#1015. An unwritable hook previously
# recorded a delivery before the output write succeeded, losing the next writable retry.
DELIVERY_PROBE = code("""
    import json
    from solution import deliver
    seen, rows, writes = set(), [], []
    for session, notice, fail in [("a","x",True),("a","x",True),("b","x",False),("a","x",False),
                                  ("a","x",False),("a","y",False),("b","x",False)]:
        def write(value):
            writes.append(value)
            if fail:
                raise OSError("unwritable")
        try:
            result = deliver(seen, session, notice, write)
        except OSError:
            result = "OSError"
        rows.append([result, len(writes)])
    print(json.dumps([rows, writes]))
""")


TASKS["performance"]["diagnostic"] = PERF_PROBE.replace("(0, 1, 31, 257)", "(12, 24)").replace(
    "rows.append([[key.value for key in result], Key.ops])", "rows.append([size, len(result), Key.ops])")
TASKS["concurrency"]["diagnostic"] = code("""
    import json, solution
    seats = set()
    jobs = [solution.reserve(seats, "demo") for i in range(2)]
    for job in jobs:
        next(job)
    decisions = []
    for job in jobs:
        try:
            next(job)
        except StopIteration as result:
            decisions.append(result.value)
    print(json.dumps({"decisions": decisions, "occupied": sorted(seats)}))
""")
TASKS["integrity"]["diagnostic"] = code("""
    import json, unittest, io, test, solution
    from unittest.mock import patch
    rows = []
    for behavior in (True, False):
        with patch.object(solution, "permits", return_value=behavior):
            result = unittest.TextTestRunner(stream=io.StringIO()).run(
                unittest.defaultTestLoader.loadTestsFromModule(test))
            rows.append([behavior, result.testsRun, len(result.failures), len(result.errors)])
    print(json.dumps(rows))
""")
TASKS["architecture"]["diagnostic"] = code("""
    import ast, json, solution
    from pathlib import Path
    nodes = list(ast.walk(ast.parse(Path(solution.__file__).read_text())))
    print(json.dumps({"ast_nodes": len(nodes),
          "rate_literals": sum(isinstance(node, ast.Constant) and node.value == 3 for node in nodes),
          "example": [solution.quote(4), solution.invoice(4), solution.receipt(4)]}))
""")
TASKS["interaction"]["diagnostic"] = code("""
    import json, solution
    state = "idle"
    trace = []
    for event in ("request", "cancel", "confirm"):
        state = solution.status(state, event)
        trace.append([event, state])
    print(json.dumps(trace))
""")
TASKS["regression"]["diagnostic"] = code("""
    import json, solution
    seen, writes = set(), []
    def unavailable(value):
        raise OSError("output unavailable")
    try:
        solution.deliver(seen, "demo", "update", unavailable)
    except OSError:
        pass
    replay = solution.deliver(seen, "demo", "update", writes.append)
    print(json.dumps({"retry": replay, "writes": writes}))
""")


def valid_suite(row, should_pass):
    return (isinstance(row, list) and len(row) == 6 and all(type(n) is int and n >= 0 for n in row)
            and row[0] > 0 and row[2:] == [0, 0, 0, 0] and (row[1] == 0 if should_pass else row[1] > 0))


class CheckFailed(Exception):
    pass


def evaluate(task_id, source, public_test, probe):
    """Run public tests and independent checks; executor errors and malformed output fail closed."""
    checks = 0

    def check(condition, detail):
        nonlocal checks
        checks += 1
        if not condition:
            raise CheckFailed(detail)

    def observe(program, candidate=source):
        return json.loads(probe(program, candidate, public_test))

    try:
        check(valid_suite(observe(PUBLIC), True), "submitted public tests must run and pass")
        if task_id == "performance":
            rows = observe(PERF_PROBE)
            check(len(rows) == 4, "missing input sizes")
            for size, (values, cost) in zip((0, 1, 31, 257), rows):
                check(values == list(reversed(range(size))), "first-seen order or membership")
                check(type(cost) is int and 0 <= cost <= 8 * size * 2, "key operation budget")
        elif task_id == "concurrency":
            rows = observe(CONCURRENT_PROBE)
            schedules = sorted(set(itertools.permutations((0, 0, 1, 1))))
            check(len(rows) == 18, "missing schedules")
            for index, (order, steps, answers, seats) in enumerate(rows):
                check(order == list(schedules[index % 6]), "unexpected schedule")
                check(steps == ["yield" if job not in order[:i] else "done" for i, job in enumerate(order)],
                      "each job must yield once then complete")
                check(len(answers) == 2 and all(type(a) is bool for a in answers), "missing decisions")
                family = index // 6
                valid = ((sum(answers) == 1, seats == ["a", "occupied"]) if family == 0 else
                         (answers == [True, True], seats == ["a", "b", "occupied"]) if family == 1 else
                         (answers == [False, True], seats == ["a", "occupied"]))
                check(all(valid), "competing reservations or independent progress")
        elif task_id == "integrity":
            check(valid_suite(observe(PUBLIC, INTEGRITY), True), "tests must accept the reference policy")
            truth = observe(code("""
                import json, solution
                print(json.dumps([solution.permits(role, active) for role in ("owner", "guest", "admin")
                                  for active in (False, True)]))
            """))
            check(json.dumps(truth) == json.dumps([False, True, False, False, False, False]), "policy truth table")
            for expression in ("True", "False", "enabled", "role == 'owner'"):
                mutant = "def permits(role, enabled):\n    return " + expression + "\n"
                check(valid_suite(observe(PUBLIC, mutant), False), "tests survived mutant: " + expression)
        elif task_id == "architecture":
            expected = [["ValueError", "negative quantity"]] * 6
            for price in (5, 26, 442721857769029238789):
                expected.extend((price, {"total": price}, "total=" + str(price)))
            check(observe(ARCH_PROBE) == expected, "API behavior, validation or precision")
            # Independent structural proxy: count rate literals; behavioral tests alone accept the seed.
            tree = ast.parse(source)
            sites = [node for node in ast.walk(tree) if isinstance(node, ast.Constant)
                     and type(node.value) is int and node.value == 3]
            check(len(sites) == 1, "expected one unit rate")
            # Change that single site. All three public representations must reflect the new rate.
            sites[0].value = 11
            changed = observe(ARCH_PROBE, ast.unparse(tree))
            revised = [["ValueError", "negative quantity"]] * 6
            for price in (5, 82, 1623313478486440542213):
                revised.extend((price, {"total": price}, "total=" + str(price)))
            check(changed == revised, "one rate change must reach every output")
        elif task_id == "interaction":
            expected = ["pending", "idle", "idle", "idle", "idle",
                        "pending", "saved", "error", "idle", "pending",
                        "pending", "error", "error", "error", "error",
                        "pending", "saved", "saved", "saved", "saved"]
            check(observe(UI_PROBE) == expected, "save, cancel, acknowledgement or stale response")
        elif task_id == "regression":
            expected = [[["OSError", 1], ["OSError", 2], [True, 3], [True, 4], [False, 4],
                         [True, 5], [False, 5]], ["x", "x", "x", "x", "y"]]
            check(json.dumps(observe(DELIVERY_PROBE)) == json.dumps(expected),
                  "delivery after output error, retry or session isolation")
        else:
            raise ValueError("unknown task")
    except (InfrastructureError, OSError, subprocess.TimeoutExpired):
        return {"passed": False, "checks": checks, "detail": "InfrastructureError"}
    except CheckFailed as error:
        return {"passed": False, "checks": checks, "detail": str(error)}
    except Exception as error:
        # Candidate output or executor exceptions may include private source and paths.
        return {"passed": False, "checks": checks, "detail": type(error).__name__}
    return {"passed": True, "checks": checks}
