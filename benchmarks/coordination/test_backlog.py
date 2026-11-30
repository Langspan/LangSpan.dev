"""The backlog scorer (issue #879) against a real bare remote, real commits and real test runs.
A process and Git test: what is verified is Git's history and the exit status of a command run on each tree."""

import subprocess
import tempfile
import unittest
from pathlib import Path

import backlog
import shared_checkout as shared

TEST = "python3 -c 'import sys; sys.exit(open(\"ok\").read() != \"yes\")'"


class Backlog(unittest.TestCase):
    def test_a_broken_landing_is_counted_though_a_later_one_repairs_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            seed = work / "seed"
            seed.mkdir()
            shared.git(seed, "init", "-q", "-b", "main")
            shared.identify(seed)
            (seed / "ok").write_text("yes")
            shared.git(seed, "add", "ok")
            shared.git(seed, "commit", "-q", "-m", "start")
            (clone,) = shared.prepare(work, seed)
            for index, content in enumerate(("yes", "no", "yes")):
                (clone / "ok").write_text(content)
                (clone / "n").write_text(str(index))
                shared.git(clone, "add", "n")
                shared.git(clone, "commit", "-q", "-am", "change %d" % index)
                shared.git(clone, "push", "-q", "origin", "main")
            result = backlog.score(work / "origin.git", TEST, 60)
            self.assertEqual([row["verified"] for row in result["landed"]], [True, False, True])
            self.assertEqual((result["verified"], result["breakages"]), (2, 1))


if __name__ == "__main__":
    unittest.main()
