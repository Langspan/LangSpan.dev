"""Unit tests of the scripts/ ownership and ceiling ratchet.

    python3 -I -B scripts/ratchets/test_scripts_owners.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class ScriptsOwnersRatchet(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("scripts/a.py", "print('a')\n")
        self.ws.write("scripts/tools/helper.py", "print('helper')\n")
        self.ws.write("scripts/manual_only.sh", "echo ok\n")
        self.ws.write(".github/workflows/ci.yml", "run: python3 scripts/a.py\n")
        self.ws.write("tests/tools.rs", 'let _ = ("scripts/tools", "scripts/ratchets");\n')
        self.ws.write("docs/run.md", "Run `bash scripts/manual_only.sh`.\n")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "# scripts/ ownership\n"
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )

    def test_matching_table_and_ceiling_passes(self):
        self.assertEqual(self.ws.check(), ([], []))

    def test_missing_owner_row_fails_with_rule_and_fix(self):
        self.ws.write("scripts/unlisted.py", "")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t5\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/unlisted.py: no owner row; add it to scripts/ratchets/scripts-owners.tsv "
                "with its owner and the file that runs it",
            ],
        )

    def test_stale_owner_row_fails_with_rule_and_fix(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/gone.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/ratchets/scripts-owners.tsv: scripts/gone.py does not exist; "
                "remove its row and lower the ceiling",
            ],
        )

    def test_missing_consumer_or_unmentioned_script_fails(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/missing.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(
            self.ws.check()[0],
            [
                "scripts/a.py: consumer .github/workflows/missing.yml does not exist; "
                "point scripts/ratchets/scripts-owners.tsv to the file that runs it or delete the unused script",
            ],
        )
        self.ws.write(".github/workflows/ci.yml", "run: echo nothing\n")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(
            self.ws.check()[0],
            [
                "scripts/a.py: consumer .github/workflows/ci.yml does not mention a.py; "
                "point scripts/ratchets/scripts-owners.tsv to the file that runs it or delete the unused script",
            ],
        )

    def test_manual_row_without_a_doc_is_refused(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/manual_only.sh\thook\tmanual\n",
        )
        with self.assertRaisesRegex(
            ratchets.RatchetError,
            r"scripts/manual_only\.sh is run by hand; name the doc that tells a person to run it",
        ):
            ratchets.load_scripts_owners(self.ws.root)

    def test_self_consumer_and_manual_doc_validation(self):
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\tscripts/a.py\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/missing.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\tscripts/tools/helper.py\n",
        )
        failures = self.ws.check()[0]
        self.assertEqual(
            failures,
            [
                "scripts/a.py: consumer scripts/a.py cannot be inside scripts/a.py; "
                "point scripts/ratchets/scripts-owners.tsv to an external caller",
                "scripts/manual_only.sh: consumer docs/missing.md does not exist; "
                "point scripts/ratchets/scripts-owners.tsv to the file that runs it or delete the unused script",
                "scripts/tools: consumer scripts/tools/helper.py cannot be inside scripts/tools; "
                "point scripts/ratchets/scripts-owners.tsv to an external caller",
            ],
        )
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(self.ws.check(), ([], []))

    def test_ceiling_blocks_growth_even_with_valid_row_and_requires_shrinking(self):
        self.ws.write("scripts/extra.py", "")
        self.ws.write(".github/workflows/ci.yml", "run: python3 scripts/a.py && python3 scripts/extra.py\n")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "ceiling\t4\n"
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/extra.py\tchecks\t.github/workflows/ci.yml\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        self.assertEqual(
            self.ws.check()[0],
            [
                "scripts/ has 5 entries, 4 allowed; fold new tooling into an existing script "
                "or retire one before adding to scripts/",
            ],
        )
        self.ws.remove("scripts/extra.py")
        self.ws.remove("scripts/a.py")
        self.ws.write(
            ratchets.SCRIPTS_OWNERS,
            "# scripts/ ownership\n"
            "ceiling\t4\n"
            "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
            "scripts/ratchets\tchecks\ttests/tools.rs\n"
            "scripts/tools\tcli\ttests/tools.rs\n",
        )
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1, improvements)
        self.assertIn("scripts/ratchets/scripts-owners.tsv: scripts/ has 3 entries", improvements[0])

        import contextlib
        import io

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ratchets.main(["ratchets.py", "--check", self.ws.root])
        self.assertEqual(code, 0, out.getvalue())
        self.assertIn("improved: scripts/ratchets/scripts-owners.tsv:", out.getvalue())

        self.ws.tighten(ratchets.SCRIPTS_OWNERS)
        with open(os.path.join(self.ws.root, ratchets.SCRIPTS_OWNERS), encoding="utf-8") as f:
            self.assertEqual(
                f.read(),
                "# scripts/ ownership\n"
                "ceiling\t3\n"
                "scripts/manual_only.sh\thook\tmanual\tdocs/run.md\n"
                "scripts/ratchets\tchecks\ttests/tools.rs\n"
                "scripts/tools\tcli\ttests/tools.rs\n",
            )
        self.assertEqual(self.ws.check(), ([], []))

        self.ws.write("scripts/extra.py", "")
        self.ws.tighten(ratchets.SCRIPTS_OWNERS)
        with open(os.path.join(self.ws.root, ratchets.SCRIPTS_OWNERS), encoding="utf-8") as f:
            self.assertIn("ceiling\t3\n", f.read())

    def test_malformed_scripts_owners_raises_ratchet_error(self):
        for body in (
            "scripts/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\tfour\nscripts/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\t4\nceiling\t4\nscripts/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\n",
            "ceiling\t4\nscripts/a.py\tchecks\t.github/workflows/ci.yml\textra\n",
            "ceiling\t4\nscripts/sub/a.py\tchecks\t.github/workflows/ci.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\t../outside.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\t/abs/path.yml\n",
            "ceiling\t4\nscripts/a.py\tchecks\t.github/workflows/ci.yml\nscripts/a.py\tcli\ttests/tools.rs\n",
        ):
            with self.subTest(body=body):
                self.ws.write(ratchets.SCRIPTS_OWNERS, body)
                with self.assertRaises(ratchets.RatchetError):
                    self.ws.check()

    def test_repository_scripts_owners_passes_and_blocks_planted_violations(self):
        from pathlib import Path

        repo = Path(HERE).parents[1]
        self.assertEqual(ratchets.scripts_owners_failures(str(repo)), [])
        ceiling, rows = ratchets.load_scripts_owners(str(repo))
        self.assertEqual(ceiling, len(rows))
        ws = Workspace(self)
        table = (repo / ratchets.SCRIPTS_OWNERS).read_text(encoding="utf-8")
        ws.write(ratchets.SCRIPTS_OWNERS, table)
        for path in rows:
            if path != "scripts/ratchets":
                ws.write(path, "")
        for _, consumer in rows.values():
            if consumer is not None:
                ws.write(consumer, (repo / consumer).read_text(encoding="utf-8", errors="replace"))
        self.assertEqual(ratchets.scripts_owners_failures(ws.root), [])

        ws.write("scripts/planted.py", "")
        ws.write(
            ratchets.SCRIPTS_OWNERS,
            table + "scripts/planted.py\tchecks\t.github/workflows/check.yml\n",
        )
        ws.write(
            ".github/workflows/check.yml",
            (repo / ".github/workflows/check.yml").read_text(encoding="utf-8") + "\n# planted.py\n",
        )
        self.assertEqual(
            ratchets.scripts_owners_failures(ws.root),
            [
                f"scripts/ has {ceiling + 1} entries, {ceiling} allowed; fold new tooling into "
                "an existing script or retire one before adding to scripts/",
            ],
        )


if __name__ == "__main__":
    unittest.main()
