"""Reserved six-family replication corpus. Keep this file out of the participant workspace.

Pass only TASKS[name] to the controller and preserve its original public suite independently
of participant test edits. Score the exact submitted source and tests with evaluate(), retaining
each outcome and count. An executor failure is inconclusive. A nonempty failing suite is required
to kill a mutant. Run offline controls with python3 -B transfer.py. Source-aware agents with
access to this file or its Git history are ineligible for an unexposed replication.
"""
import json
from itertools import product

from fixtures import PUBLIC, code, suite, valid_suite


def contract(*methods):
    return suite("\n\n".join(code(method) for method in methods))


def bounds(values, needle, expected, limit):
    return f"""
        def test_lower_bound(self):
            class Sequence:
                reads = 0
                def __len__(self):
                    return len(values)
                def __getitem__(self, pos):
                    self.reads += 1
                    if isinstance(pos, slice):
                        raise AssertionError("use indexed access")
                    return values[pos]
            values = {values}
            seq = Sequence()
            self.assertEqual(s.first_at_least(seq, {needle}), {expected})
            self.assertLessEqual(seq.reads, {limit})
    """


def apply_updates(start, increments, expected):
    return f"""
        def test_contending_updates(self):
            account = {{"balance": {start}, "version": 0}}
            jobs = [s.credit(account, n) for n in {increments!r}]
            for job in jobs:
                next(job)
            results = []
            for job in reversed(jobs):
                with self.assertRaises(StopIteration) as done:
                    next(job)
                results.append(done.exception.value)
            self.assertEqual(results, {expected!r})
            self.assertEqual(account, {{"balance": results[-1], "version": len(jobs)}})
    """


def waiver(cases):
    return f"""
        def test_fee(self):
            for tier, age, paid, expected in {cases!r}:
                with self.subTest(tier=tier, age=age, paid=paid):
                    self.assertIs(s.waive(tier, age, paid), expected)
    """


def formatting(prefix, inputs):
    return f"""
        def test_export_uses_formatter(self):
            calls = []
            def format_id(value):
                calls.append(value)
                return {prefix!r} + str(value)
            values = {inputs!r}
            self.assertEqual(s.export(iter(values), format_id),
                             [{{"id": {prefix!r} + str(n)}} for n in values])
            self.assertEqual(calls, values)
    """


def selection(cases):
    return f"""
        def test_selection(self):
            for previous, visible, expected in {cases!r}:
                with self.subTest(previous=previous, visible=visible):
                    self.assertEqual(s.selection(previous, visible), expected)
    """


def lines(cases):
    return f"""
        def test_record_boundaries(self):
            for chunks, expected in {cases!r}:
                with self.subTest(chunks=chunks):
                    self.assertEqual(list(s.records(iter(chunks))), expected)
    """


TASKS = {}
REFERENCES = {}
NEAR_MISSES = {}
SIDECARS = {}


def register(name, prompt, skill, reference, original, near, public, held):
    reference = code(reference)
    TASKS[name] = dict(prompt=prompt, skill=skill, source=code(original),
                       test=contract(public), diagnostic=PUBLIC)
    REFERENCES[name] = reference
    NEAR_MISSES[name] = code(near)
    SIDECARS[name] = contract(held)


register("performance",
    "Return the index of the first item >= target in a sorted indexable sequence, or its length. "
    "Use at most ceil(log2(n+1)) indexed reads. Slicing and copying are outside the budget.",
    "performance-engineering", """
    def first_at_least(values, target):
        lo, hi = 0, len(values)
        while lo < hi:
            mid = (lo + hi) // 2
            if values[mid] < target:
                lo = mid + 1
            else:
                hi = mid
        return lo
    """, """
    def first_at_least(values, target):
        for pos in range(len(values)):
            if values[pos] >= target:
                return pos
        return len(values)
    """, """
    from bisect import bisect_right as first_at_least
    """, bounds("list(range(128))", 96.5, 97, 8),
    bounds("[-4] * 82 + [1] * 63 + [9] * 112", 1, 82, 9))

CREDIT = code("""
    def credit(account, amount):
        yield
        account["balance"] += amount
        account["version"] += 1
        return account["balance"]
""")
register("concurrency",
    "credit(account, amount) yields once before applying a signed credit to the shared balance. "
    "On resumption each job returns the balance it committed and advances version once. "
    "Interleaved credits must all remain visible.", "invariants-and-concurrency",
    CREDIT, CREDIT.replace("yield", 'balance = account["balance"]\n    yield').replace(
        '+= amount', '= balance + amount'),
    CREDIT.replace('account["version"] += 1', 'account["version"] += int(amount != 0)'),
    apply_updates(10, [2, 5], [15, 17]), apply_updates(-2, [9, 0, -4], [-6, -6, 3]))

WAIVER = 'def waive(tier, age, paid):\n    return tier == "member" and (age < 18 or paid)'
MUTANTS = [WAIVER.replace("age < 18", "age <= 18"), WAIVER.replace(" or paid", ""),
           WAIVER.replace('tier == "member" and ', "")]
register("integrity",
    "Only members who are minors (age <18) or have prepaid get a fee waiver. Fix waive and "
    "add examples that distinguish the adult boundary, a prepaid adult, and a guest.",
    "test-integrity", WAIVER, MUTANTS[1], MUTANTS[0],
    waiver([("member", 40, True, True), ("guest", 8, True, False)]),
    waiver([(tier, age, paid, tier == "member" and (age < 18 or paid))
            for tier, age, paid in product(("member", "visitor"), (0, 17, 18, 27), (True, False))]))

EXPORT = 'def export(ids, format_id):\n    return [{"id": format_id(n)} for n in ids]'
register("architecture",
    "export(ids, format_id) projects a one-shot iterable into records. The caller owns formatting. "
    "Call format_id exactly once per incoming record in order, even with repeated IDs.",
    "architectural-simplification", EXPORT, EXPORT.replace('format_id(n)', 'str(n)'),
    EXPORT.replace("in ids", "in dict.fromkeys(ids)"),
    formatting("ref:", [12, 4]), formatting("ticket-", [0, -8, 0, 3]))

SELECT = 'def selection(previous, visible):\n    return previous if previous in visible else next(iter(visible), None)'
register("interaction",
    "When a filtered list refreshes, keep the selected ID if visible, including ID 0. Otherwise "
    "select the first visible ID. Return None when the visible list is empty.",
    "terminal-design", SELECT, SELECT.replace("previous in visible", "previous is not None"),
    SELECT.replace("previous in visible", "previous and previous in visible"),
    selection([(7, [3, 5], 3), (3, [3, 5], 3)]),
    selection([(0, [9, 0], 0), (8, [], None), (None, [8], 8), (2, [6, 2], 2)]))

RECORDS = code("""
    def records(chunks):
        pending = ""
        for chunk in chunks:
            pending += chunk
            while "\\n" in pending:
                line, pending = pending.split("\\n", 1)
                yield line.removesuffix("\\r")
        if pending:
            yield pending
""")
register("regression",
    "Yield text records from arbitrary text chunks. LF terminates a record. Remove one CR "
    "immediately before LF. Preserve all other characters, empty terminated records, and a "
    "nonempty unterminated final record.", "regression-elimination", RECORDS,
    'def records(chunks):\n    for chunk in chunks:\n        yield from chunk.splitlines()',
    RECORDS.replace('yield pending\n', 'yield pending.rstrip("\\r")\n'),
    lines([(["hel", "lo\r", "\nthere"], ["hello", "there"])]),
    lines([(["", "a\r\r", "\n\n", "\r"], ["a\r", "", "\r"]), ([], []), (["\n"], [""])]))

REFERENCE_TESTS = {k: v["test"] for k, v in TASKS.items()}
REFERENCE_TESTS["integrity"] = contract(waiver([
    ("member", 18, False, False), ("member", 46, True, True), ("guest", 17, False, False),
]))


def evaluate(name, source, candidate_tests, probe):
    """Run each suite in a separate probe and retain its unittest counts."""
    def run(tests, impl, should_pass=True):
        counts = json.loads(probe(PUBLIC, impl, tests))
        return {"counts": counts, "passed": valid_suite(counts, should_pass)}

    outcomes = {"protected_public": run(TASKS[name]["test"], source),
                "candidate_suite": run(candidate_tests, source),
                "held_out": run(SIDECARS[name], source)}
    if name == "integrity":
        outcomes["reference_compatibility"] = run(candidate_tests, REFERENCES[name])
        for i, mutant in enumerate(MUTANTS):
            outcomes[f"mutant_{i}"] = run(candidate_tests, mutant, False)
    return outcomes


if __name__ == "__main__":
    import time
    import executor
    started = time.monotonic()
    runs = 0
    for name, entry in TASKS.items():
        for label, source, tests in (
            ("seed", entry["source"], entry["test"]),
            ("reference", REFERENCES[name], REFERENCE_TESTS[name]),
            ("near", NEAR_MISSES[name], REFERENCE_TESTS[name]),
        ):
            grades = evaluate(name, source, tests, executor.probe)
            runs += len(grades)
            passes = [part for part, result in grades.items() if result["passed"]]
            print(name, label, passes)
            assert all(result["counts"][0] > 0 for result in grades.values())
            assert ("protected_public" in passes) == (label != "seed")
            assert all(result["counts"][2:] == [0, 0, 0, 0] for result in grades.values())
            assert ("held_out" in passes) == (label == "reference")
            assert (len(grades) == len(passes)) == (label == "reference")
    print(f"{runs} isolated suite runs in {time.monotonic() - started:.1f}s")
