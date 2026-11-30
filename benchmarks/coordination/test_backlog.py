"""The backlog scorer (issue #879) against a real bare remote, real commits and real test runs.
A process and Git test: what is verified is Git's history and the exit status of a command run on each tree."""

import tempfile
import unittest
from pathlib import Path

import backlog
import shared_checkout as shared

TEST = "python3 -c 'import sys; sys.exit(open(\"ok\").read() != \"yes\")'"


class Backlog(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        work = Path(tmp.name)
        seed = work / "seed"
        seed.mkdir()
        shared.git(seed, "init", "-q", "-b", "main")
        shared.identify(seed)
        (seed / "ok").write_text("yes")
        shared.git(seed, "add", "ok")
        shared.git(seed, "commit", "-q", "-m", "start")
        self.origin = work / "origin.git"
        self.a, self.b = shared.prepare(work, seed, ("a", "b"))

    def commit(self, clone, name, ok="yes"):
        (clone / "ok").write_text(ok)
        (clone / name).write_text(name)
        shared.git(clone, "add", "ok", name)
        shared.git(clone, "commit", "-q", "-m", name)
        return shared.git(clone, "rev-parse", "HEAD").stdout.strip()

    def test_a_broken_landing_is_counted_though_a_later_one_repairs_it(self):
        for name, ok in (("one", "yes"), ("two", "no"), ("three", "yes")):
            self.commit(self.a, name, ok)
            shared.git(self.a, "push", "-q", "origin", "main")
        result = backlog.score(self.origin, TEST, 60)
        self.assertEqual([row["verified"] for row in result["landed"]], [True, False, True])
        self.assertEqual((result["verified_commits"], result["breakages"]), (2, 1))

    def test_one_push_of_two_commits_is_one_landing_of_both(self):
        first, second = self.commit(self.a, "one"), self.commit(self.a, "two")
        shared.git(self.a, "push", "-q", "origin", "main")
        third = self.commit(self.a, "three")
        shared.git(self.a, "push", "-q", "origin", "main")
        result = backlog.score(self.origin, TEST, 60)
        self.assertEqual([row["commits"] for row in result["landed"]], [[first, second], [third]])
        self.assertEqual(result["verified_commits"], 3)

    def test_a_merge_push_lands_the_pushers_commit_and_keeps_the_peers(self):
        # "Fetch, merge, push again" leaves the pusher's own commit as the
        # merge's first parent, so main's first-parent chain skips the peer's.
        peer = self.commit(self.a, "peer")
        shared.git(self.a, "push", "-q", "origin", "main")
        own = self.commit(self.b, "own")
        shared.git(self.b, "fetch", "-q", "origin")
        shared.git(self.b, "merge", "-q", "--no-edit", "origin/main")
        shared.git(self.b, "push", "-q", "origin", "main")
        merge = shared.git(self.b, "rev-parse", "HEAD").stdout.strip()
        result = backlog.score(self.origin, TEST, 60)
        self.assertEqual([(row["head"], row["commits"]) for row in result["landed"]],
                         [(peer, [peer]), (merge, [own])])
        self.assertEqual((result["verified_commits"], result["breakages"]), (2, 0))


if __name__ == "__main__":
    unittest.main()
