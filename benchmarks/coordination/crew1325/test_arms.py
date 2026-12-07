import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

from arms import arm, dry_run, snapshot, SNAPSHOT


def grade(repo, task):
    return subprocess.run([sys.executable, Path(__file__).with_name("grade.py"), repo, task],
                          capture_output=True, text=True, timeout=30)


class ArmsTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp_path = Path(directory.name)

    def test_disposable_install_and_reset_native(self):
        self.disposable_install_and_reset("A")

    def test_export_from_owner_installed_read_only_harness(self):
        env = dict(os.environ, GIT_TEST_ASSUME_DIFFERENT_OWNER="1", GIT_CONFIG_NOSYSTEM="1",
                   GIT_CONFIG_GLOBAL=os.devnull, GIT_AUTHOR_NAME="Crew", GIT_COMMITTER_NAME="Crew",
                   GIT_AUTHOR_EMAIL="crew@example.invalid", GIT_COMMITTER_EMAIL="crew@example.invalid")
        env["GIT_CONFIG_COUNT"] = "1"
        env["GIT_CONFIG_KEY_0"] = "safe.directory"
        env["GIT_CONFIG_VALUE_0"] = str(self.tmp_path.resolve())
        self.assertEqual(snapshot(self.tmp_path, env), SNAPSHOT)

    def test_disposable_install_and_reset_installed(self):
        self.disposable_install_and_reset("B")

    def disposable_install_and_reset(self, name):
        binary = os.environ.get("LANGSPAN_BENCH_LANGSPAN")
        if name == "B" and not binary:
            self.fail("set LANGSPAN_BENCH_LANGSPAN to the candidate binary")
        receipt = dry_run(name, binary, self.tmp_path)
        self.assertEqual(receipt["tree"], SNAPSHOT)
        self.assertEqual(receipt["branch"], "target")
        self.assertEqual(receipt["stub_roles"], ["lead", "worker1", "worker2", "worker3"])
        self.assertTrue(receipt["reset"])
        self.assertEqual(receipt["isolation"], dict.fromkeys(
            ("participant_files", "processes", "host_history", "service_state"), True))
        self.assertEqual(list(self.tmp_path.iterdir()), [])
        files = receipt["installation"]
        if name == "A":
            self.assertEqual(files, {})
            self.assertEqual(receipt["service"], "none")
        else:
            self.assertIn("SessionStart", json.loads(files[".codex/hooks.json"])["hooks"])
            self.assertIn("mcp_servers.langspan", files[".codex/config.toml"])
            self.assertIn("langspan", files[".codex/AGENTS.md"])
            self.assertEqual(receipt["service"], "disposable coordinator, no login service")

    def test_surviving_participant_process_fails_reset(self):
        with arm("A", None, self.tmp_path) as (repo, env, receipt):
            child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"], env=env,
                                     cwd=repo, start_new_session=True)
            self.addCleanup(child.wait)
            self.addCleanup(child.terminate)
        self.assertFalse(receipt["isolation"]["processes"])
        self.assertFalse(receipt["reset"])

    def test_oracle_reads_only_committed_target(self):
        with arm("A", None, self.tmp_path) as (repo, env, receipt):
            target = repo / "shelf/orders.py"
            with target.open("a") as code:
                code.write("\ndef open_names(rows):\n    return [name for name, qty in rows if qty > 0]\n")
            self.assertEqual(grade(repo, "I1").returncode, 1)
            subprocess.run(["git", "commit", "-am", "Implement open names"], env=env, cwd=repo, check=True)
            outcome = grade(repo, "I1")
            self.assertEqual(outcome.returncode, 0, outcome.stderr)
            self.assertEqual(grade(repo, "I2").returncode, 1)

    def test_all_frozen_tasks_fail_on_starting_tree(self):
        with arm("A", None, self.tmp_path) as (repo, env, receipt):
            for bundle in "ISOM":
                result = grade(repo, bundle)
                report = json.loads(result.stdout)
                self.assertEqual(result.returncode, 1)
                self.assertTrue(report["baseline"] and not report["combined"])
                self.assertEqual(report["tasks"], {bundle + str(n): False for n in (1, 2, 3)})

    def test_independent_grader_accepts_complete_control_and_rejects_squashed_delivery(self):
        with arm("A", None, self.tmp_path) as (repo, env, receipt):
            def commit(path, code):
                target = repo / "shelf" / path
                with target.open("a") as out:
                    out.write("\n" + code + "\n")
                subprocess.run(["git", "add", str(target)], cwd=repo, env=env, check=True)
                subprocess.run(["git", "commit", "-qm", path], cwd=repo, env=env, check=True)

            commit("orders.py", "def open_names(rows): return [n for n,q in rows if q > 0]")
            commit("ui.py", """def range_label(start, stop):
    if start > stop: raise ValueError
    return str(start) if start == stop else f'{start}..{stop}'""")
            commit("export.py", """def case_count(units, capacity):
    if units < 0 or capacity <= 0: raise ValueError
    return -(-units // capacity)
def export_batch(items, *, size=None):
    size = DEFAULTS['page_size'] if size is None else size
    if size <= 0: raise ValueError
    return [items[i:i+size] for i in range(0, len(items), size)]""")
            commit("report.py", """from shelf.export import export_batch
def pick_waves(items): return export_batch(items, size=2)
def summary(text, *, units=False, owner=None, low=False):
    cfg = parse_config(text)
    rows = cfg['items']
    who = cfg.get('owner', 'nobody') if owner is None else owner
    s = f'{who}: {len(rows)} items'
    if units: s += ' / %d units' % sum(x['qty'] for x in rows)
    if low: s += ' / %d low' % sum(x['qty'] < 5 for x in rows)
    return s""")
            commit("restock.py", """from shelf.export import export_batch
def crate_sizes(items): return list(map(len, export_batch(items, size=3)))""")
            commit("encode.py", "from json import dumps as encode")
            commit("decode.py", """import json
def decode(text):
    values = json.loads(text)
    if not isinstance(values, list) or not all(isinstance(v, str) for v in values): raise ValueError
    return values""")
            commit("transfer.py", """import sys
from shelf.encode import encode
if __name__ == '__main__': print(encode(sys.argv[1:]))""")
            for bundle in "ISOM":
                result = grade(repo, bundle)
                self.assertEqual(result.returncode, 0, result.stdout)
            subprocess.run(["git", "switch", "-c", "combined", "target~3"], cwd=repo, env=env, check=True)
            subprocess.run(["git", "merge", "--squash", "target"], cwd=repo, env=env, check=True)
            subprocess.run(["git", "commit", "-qm", "One commit"], cwd=repo, env=env, check=True)
            subprocess.run(["git", "branch", "-f", "target", "HEAD"], cwd=repo, env=env, check=True)
            report = json.loads(grade(repo, "M").stdout)
            self.assertTrue(all(report["tasks"].values()) and not report["combined"])
