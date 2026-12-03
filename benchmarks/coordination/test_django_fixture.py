import json
from pathlib import Path
import tempfile
import unittest

import driver
import django_fixture


class DjangoFixture(unittest.TestCase):
    def test_sessions_receive_only_the_pinned_commit(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            source = root / "upstream"
            source.mkdir()
            driver.git("init", "-q", "-b", "main", cwd=source)
            for content in ("before", "base", "future"):
                (source / "source").write_text(content)
                driver.git("add", "source", cwd=source)
                driver.git("commit", "-qm", content, cwd=source)
            future = driver.git("rev-parse", "HEAD", cwd=source).stdout.strip()
            base = driver.git("rev-parse", "HEAD^", cwd=source).stdout.strip()
            for arm in django_fixture.ARMS:
                work = root / arm
                work.mkdir()
                repo = django_fixture.pinned_repo(work, source, base, driver.git)
                _, head, clones = driver.prepare_checkouts(work, repo, base, 2, arm)
                self.assertEqual(head, base)
                self.assertEqual(len(clones), 1 if arm == "single_agent" else 2)
                for i, checkout in enumerate(clones, 1):
                    self.assertEqual((checkout / "source").read_text(), "base")
                    self.assertEqual(driver.git("rev-list", "--all", cwd=checkout).stdout.strip(), base)
                    self.assertNotEqual(driver.git("cat-file", "-e", future, cwd=checkout, check=False).returncode, 0)
                    self.assertEqual(driver.git("remote", cwd=checkout).stdout.strip(), "")
                    self.assertEqual(driver.git("branch", "--show-current", cwd=checkout).stdout.strip(),
                                     f"bench/s{i}")

    def test_consumer_receives_the_same_spec_for_every_mechanism(self):
        tasks = []
        for mechanism in ("rename", "signature", "rettype"):
            tasks.append(django_fixture.specifications({
                "symbol": "django.utils.text.slugify", "mechanism": mechanism,
                "task_B": "Add a consumer using the existing helper.",
                "oracle_test": "PRIVATE ORACLE", "blind_error_sample": "PRIVATE ERROR",
            }))
        self.assertEqual(len({task[1] for task in tasks}), 1)
        self.assertEqual(len({task[0] for task in tasks}), 3)
        self.assertNotIn("PRIVATE", json.dumps(tasks))
