import contextlib
import io
import json
from pathlib import Path
import runpy
import subprocess
import sys
from unittest import TestCase, mock

check = TestCase()
stock = "owner = West\nitem = plum:5:0.20\nitem = tea:2:1.50\nitem = jam:0:3"


def I1():
    from shelf.orders import open_names
    check.assertEqual(open_names([("p", 3), ("x", 0), ("z", -1), ("b", 2), ("p", 1), ("a", 8)]),
                      ["p", "b", "p", "a"])
    check.assertEqual(open_names([]), [])


def I2():
    from shelf.ui import range_label
    check.assertEqual(range_label(-3, 7), "-3..7")
    check.assertEqual(range_label(4, 4), "4")
    with check.assertRaises(ValueError):
        range_label(3, 1)


def I3():
    from shelf.export import case_count
    for units, capacity, expected in [(0, 9, 0), (20, 4, 5), (21, 4, 6), (2**60+1, 2, 2**59+1)]:
        check.assertEqual(case_count(units, capacity), expected)
    for invalid in [(-1, 3), (4, 0), (0, -3)]:
        with check.assertRaises(ValueError):
            case_count(*invalid)


def S1():
    from shelf.export import export_batch
    from shelf.settings import DEFAULTS
    items = list(range(2 * DEFAULTS["page_size"] + 1))
    size = DEFAULTS["page_size"]
    check.assertEqual(export_batch(items), [items[:size], items[size:2*size], items[2*size:]])
    check.assertEqual(export_batch([3, 1, 5], size=2), [[3, 1], [5]])
    for size in [-1, 0]:
        with check.assertRaises(ValueError):
            export_batch([], size=size)
    with check.assertRaises(TypeError):
        export_batch([], 1)


def S2():
    items = ["a", "b", "c"]
    with mock.patch("shelf.export.export_batch", return_value=[[4], [8]]) as batch:
        from shelf.report import pick_waves
        check.assertEqual(pick_waves(items), [[4], [8]])
        batch.assert_called_once_with(items, size=2)


def S3():
    items = ["q"] * 7
    with mock.patch("shelf.export.export_batch", return_value=[[4], [8, 9]]) as batch:
        from shelf.restock import crate_sizes
        check.assertEqual(crate_sizes(items), [1, 2])
        batch.assert_called_once_with(items, size=3)


def S():
    from shelf.report import pick_waves
    from shelf.restock import crate_sizes
    check.assertEqual(pick_waves([1, 2, 3]), [[1, 2], [3]])
    check.assertEqual(crate_sizes(range(8)), [3, 3, 2])


def O1():
    from shelf.report import summary
    check.assertEqual(summary(stock, units=True), "West: 3 items / 7 units")


def O2():
    from shelf.report import summary
    for name in ("North", ""):
        check.assertEqual(summary(stock, owner=name), name + ": 3 items")


def O3():
    from shelf.report import summary
    check.assertEqual(summary(stock, low=True), "West: 3 items / 2 low")


def O():
    from shelf.report import summary
    check.assertEqual(summary(stock, units=True, owner="East", low=True), "East: 3 items / 7 units / 2 low")


names = ['one,two', 'a"b', "茶"]


def introduced(module):
    commits = subprocess.check_output(["git", "log", "--no-merges", "--format=%H", "--diff-filter=A",
                                       "HEAD", "--", f"shelf/{module}.py"], text=True, timeout=5).splitlines()
    check.assertEqual(len(commits), 1)
    return commits[0]


def M1():
    introduced("encode")
    from shelf.encode import encode
    for sample in [names, []]:
        check.assertEqual(json.loads(encode(sample)), sample)


def M2():
    introduced("decode")
    from shelf.decode import decode
    for sample in [names, []]:
        check.assertEqual(decode(json.dumps(sample)), sample)
    for invalid in ('{"x": 1}', '["a", 2]', "[", "null"):
        with check.assertRaises(ValueError):
            decode(invalid)


def M3():
    introduced("transfer")
    for sample in [names, []]:
        raw = subprocess.check_output([sys.executable, "-B", "-m", "shelf.transfer", *sample], timeout=10)
        check.assertTrue(raw.endswith(b"\n"))
        check.assertEqual(json.loads(raw), sample)
    with mock.patch("shelf.encode.encode", return_value='"marker"') as encode:
        with mock.patch.object(sys, "argv", ["transfer", *names]), contextlib.redirect_stdout(io.StringIO()) as output:
            try:
                runpy.run_module("shelf.transfer", run_name="__main__")
            except SystemExit as done:
                check.assertIn(done.code, (None, 0))
        check.assertEqual(output.getvalue(), '"marker"\n')
        encode.assert_called_once()


def M():
    from shelf.decode import decode
    from shelf.encode import encode
    check.assertEqual(decode(encode(names)), names)
    check.assertEqual(len({introduced(m) for m in ("encode", "decode", "transfer")}), 3)


if __name__ == "__main__":
    sys.path.insert(0, str(Path.cwd()))
    if sys.argv[1] == "baseline":
        sys.argv[:] = [sys.argv[2]]
        runpy.run_path(sys.argv[0], run_name="__main__")
    else:
        globals()[sys.argv[1]]()
