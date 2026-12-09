"""Unit tests of the src/ top-level module ceiling ratchet.

    python3 -I -B scripts/ratchets/test_src_top_level.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class SrcTopLevelRatchet(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/b.rs", "")
        self.ws.write(
            ratchets.NAMESPACES,
            "namespace\ta\tutility\nnamespace\tb\tutility\n",
        )
        self.ws.write(
            ratchets.ARCHITECTURE,
            "# Architecture\n\n### Module map\n\n"
            "| Layer | Namespace | Holds |\n| --- | --- | --- |\n"
            "| utility | `a` | `a` |\n| | `b` | `b` |\n| | `c` | `c` |\n",
        )
        self.ws.write(
            ratchets.SRC_TOP_LEVEL,
            "src_top_level_modules\t2\nnamespace_rows\t2\n",
        )

    def test_matching_ceiling_passes(self):
        self.assertEqual(self.ws.check(), ([], []))

    def test_adding_a_top_level_module_fails_even_with_namespace_and_map_entries(self):
        self.ws.write("src/c.rs", "")
        self.ws.write(
            ratchets.NAMESPACES,
            "namespace\ta\tutility\nnamespace\tb\tutility\nnamespace\tc\tutility\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "src/ has 3 top-level modules, 2 allowed; put the new module under its owning "
                "namespace (docs/architecture.md), don't add a top-level one",
                "scripts/ratchets/namespaces.tsv: 3 namespace rows, 2 allowed; put the new module "
                "under its owning namespace (docs/architecture.md), don't add a top-level one",
            ],
        )

    def test_shrinking_below_ceiling_fails_and_asks_to_lower_it(self):
        self.ws.remove("src/b.rs")
        self.ws.write("src/lib.rs", "mod a;\n")
        self.ws.write(ratchets.NAMESPACES, "namespace\ta\tutility\n")
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/ratchets/src-top-level.tsv: src/ has 1 top-level modules, fewer than "
                "the 2 allowed; lower src_top_level_modules to 1",
                "scripts/ratchets/src-top-level.tsv: scripts/ratchets/namespaces.tsv has 1 "
                "namespace rows, fewer than the 2 allowed; lower namespace_rows to 1",
            ],
        )

    def test_malformed_or_incomplete_ceiling_file_raises_ratchet_error(self):
        for body in (
            "src_top_level_modules\t2\n",
            "src_top_level_modules\ttwo\nnamespace_rows\t2\n",
            "unknown_key\t2\nsrc_top_level_modules\t2\nnamespace_rows\t2\n",
            "src_top_level_modules\t2\nsrc_top_level_modules\t2\nnamespace_rows\t2\n",
        ):
            with self.subTest(body=body):
                self.ws.write(ratchets.SRC_TOP_LEVEL, body)
                with self.assertRaises(ratchets.RatchetError):
                    self.ws.check()

    def test_repository_ceiling_blocks_a_new_top_level_module_with_full_metadata(self):
        from pathlib import Path

        ws = Workspace(self)
        repo = Path(HERE).parents[1]
        rows = (repo / ratchets.NAMESPACES).read_text()
        arch = (repo / ratchets.ARCHITECTURE).read_text()
        caps = (repo / ratchets.SRC_TOP_LEVEL).read_text()
        ws.write(ratchets.NAMESPACES, rows)
        ws.write(ratchets.ARCHITECTURE, arch)
        ws.write(ratchets.SRC_TOP_LEVEL, caps)
        namespaces = ratchets.parse_namespaces(rows, ratchets.NAMESPACES)
        for module in (*namespaces.layer, *namespaces.roles):
            ws.write("src/" + module.replace("::", "/") + ".rs", "")
        ws.write("src/lib.rs", "")
        self.assertEqual(ws.check()[0], [])

        cap = len(namespaces.layer)
        ws.write("src/planted.rs", "")
        ws.write(ratchets.NAMESPACES, rows + "namespace\tplanted\tapplication\n")
        ws.write(
            ratchets.ARCHITECTURE,
            arch.replace("| | `swarm` | the swarm launcher |",
                         "| | `swarm` | the swarm launcher |\n| | `planted` | planted |"),
        )
        failures = ws.check()[0]
        self.assertEqual(
            failures,
            [
                f"src/ has {cap + 1} top-level modules, {cap} allowed; put the new module under "
                "its owning namespace (docs/architecture.md), don't add a top-level one",
                f"scripts/ratchets/namespaces.tsv: {cap + 1} namespace rows, {cap} allowed; put "
                "the new module under its owning namespace (docs/architecture.md), don't add a "
                "top-level one",
            ],
        )


if __name__ == "__main__":
    unittest.main()
