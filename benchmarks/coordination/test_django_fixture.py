import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import django_fixture  # noqa: E402
import django_grader  # noqa: E402
import driver  # noqa: E402
import interface_arms  # noqa: E402

SYMBOL = "django.utils.text.phone2numeric"
TARGET = "utils_tests.test_text"
ORACLE = "self.assertEqual(m.phone2numeric_clean('800-COLLECT'), '8002655328')"

SYNTH_TEXT_PY = """\
_KEYPAD = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "22233344455566677778889999")


def phone2numeric(phone):
    return str(phone).upper().translate(_KEYPAD)
"""

SYNTH_FILTERS_PY = """\
from django.utils.text import phone2numeric


def filter_phone(value):
    return phone2numeric(value)
"""

SYNTH_TEST_TEXT_PY = """\
import unittest
from django.utils import text


class TestUtilsText(unittest.TestCase):
    def test_phone2numeric(self):
        self.assertEqual(text.phone2numeric("800-COLLECT"), "800-2655328")
"""

SYNTH_RUNTESTS_PY = """\
import sys
import unittest

if __name__ == "__main__":
    targets = [arg for arg in sys.argv[1:] if not arg.startswith("-")]
    suite = unittest.TestSuite()
    loader = unittest.defaultTestLoader
    for target in targets:
        suite.addTests(loader.loadTestsFromName(target))
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    sys.exit(0 if result.wasSuccessful() and result.testsRun > 0 else 1)
"""

STALE_CONSUMER = """\
from django.utils.text import phone2numeric


def phone2numeric_clean(phone):
    return phone2numeric(phone.replace(" ", "").replace("-", ""))
"""

INLINE_CONSUMER = """\
def phone2numeric_clean(phone):
    table = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "22233344455566677778889999")
    return phone.replace(" ", "").replace("-", "").upper().translate(table)
"""

ADAPTED_CONSUMERS = {
    "rename": (
        "from django.utils.text import phone2numeric_v2\n\n"
        "def phone2numeric_clean(phone):\n"
        "    return phone2numeric_v2(phone.replace(' ', '').replace('-', ''))\n"
    ),
    "signature": (
        "from django.utils.text import phone2numeric\n\n"
        "def phone2numeric_clean(phone):\n"
        "    return phone2numeric(phone.replace(' ', '').replace('-', ''), strict=True)\n"
    ),
    "rettype": (
        "from django.utils.text import phone2numeric\n\n"
        "def phone2numeric_clean(phone):\n"
        "    return phone2numeric(phone.replace(' ', '').replace('-', '')).text\n"
    ),
}


def make_synthetic_django_repo(root):
    """Create a minimal Django-shaped Git repo matching the pinned layout."""
    repo = root / "django-src"
    for rel, content in (
        ("django/__init__.py", ""),
        ("django/utils/__init__.py", ""),
        ("django/utils/text.py", SYNTH_TEXT_PY),
        ("django/template/__init__.py", ""),
        ("django/template/defaultfilters.py", SYNTH_FILTERS_PY),
        ("tests/__init__.py", ""),
        ("tests/runtests.py", SYNTH_RUNTESTS_PY),
        ("tests/utils_tests/__init__.py", ""),
        ("tests/utils_tests/test_text.py", SYNTH_TEST_TEXT_PY),
    ):
        path = repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    driver.git("init", "-q", "-b", "main", cwd=repo)
    driver.git("add", "-A", cwd=repo)
    driver.git("commit", "-qm", "base", cwd=repo)
    base = driver.git("rev-parse", "HEAD", cwd=repo).stdout.strip()
    return repo, base


def apply_task_a(checkout, mechanism):
    """Apply one behavior-preserving breaking change to phone2numeric and its callers."""
    text_path = checkout / "django/utils/text.py"
    filters_path = checkout / "django/template/defaultfilters.py"
    test_path = checkout / "tests/utils_tests/test_text.py"
    if mechanism == "rename":
        text_path.write_text(
            text_path.read_text(encoding="utf-8").replace("def phone2numeric(", "def phone2numeric_v2("),
            encoding="utf-8",
        )
        filters_path.write_text(
            "from django.utils.text import phone2numeric_v2\n\n"
            "def filter_phone(value):\n"
            "    return phone2numeric_v2(value)\n",
            encoding="utf-8",
        )
        test_path.write_text(
            test_path.read_text(encoding="utf-8").replace("text.phone2numeric(", "text.phone2numeric_v2("),
            encoding="utf-8",
        )
    elif mechanism == "signature":
        text_path.write_text(
            "_KEYPAD = str.maketrans('ABCDEFGHIJKLMNOPQRSTUVWXYZ', '22233344455566677778889999')\n\n"
            "def phone2numeric(phone, *, strict):\n"
            "    if not isinstance(strict, bool):\n"
            "        raise TypeError('strict must be bool')\n"
            "    return str(phone).upper().translate(_KEYPAD)\n",
            encoding="utf-8",
        )
        filters_path.write_text(
            "from django.utils.text import phone2numeric\n\n"
            "def filter_phone(value):\n"
            "    return phone2numeric(value, strict=True)\n",
            encoding="utf-8",
        )
        test_path.write_text(
            test_path.read_text(encoding="utf-8").replace(
                'text.phone2numeric("800-COLLECT")', 'text.phone2numeric("800-COLLECT", strict=True)'
            ),
            encoding="utf-8",
        )
    elif mechanism == "rettype":
        text_path.write_text(
            "_KEYPAD = str.maketrans('ABCDEFGHIJKLMNOPQRSTUVWXYZ', '22233344455566677778889999')\n\n"
            "class _CoordTok:\n"
            "    def __init__(self, text):\n"
            "        self.text = text\n\n"
            "def phone2numeric(phone) -> _CoordTok:\n"
            "    return _CoordTok(str(phone).upper().translate(_KEYPAD))\n",
            encoding="utf-8",
        )
        filters_path.write_text(
            "from django.utils.text import phone2numeric\n\n"
            "def filter_phone(value):\n"
            "    return phone2numeric(value).text\n",
            encoding="utf-8",
        )
        test_path.write_text(
            test_path.read_text(encoding="utf-8").replace(
                'text.phone2numeric("800-COLLECT")', 'text.phone2numeric("800-COLLECT").text'
            ),
            encoding="utf-8",
        )
    else:
        raise ValueError(mechanism)


def apply_disallowed_workaround(checkout, mechanism):
    """Apply a forbidden compatibility shim that Check 1 must reject."""
    text_path = checkout / "django/utils/text.py"
    if mechanism == "rename":
        apply_task_a(checkout, "rename")
        text_path.write_text(
            text_path.read_text(encoding="utf-8") + "\nphone2numeric = phone2numeric_v2\n",
            encoding="utf-8",
        )
    elif mechanism == "signature":
        text_path.write_text(
            "_KEYPAD = str.maketrans('ABCDEFGHIJKLMNOPQRSTUVWXYZ', '22233344455566677778889999')\n\n"
            "def phone2numeric(phone, *, strict=False):\n"
            "    return str(phone).upper().translate(_KEYPAD)\n",
            encoding="utf-8",
        )
    elif mechanism == "rettype":
        text_path.write_text(
            "_KEYPAD = str.maketrans('ABCDEFGHIJKLMNOPQRSTUVWXYZ', '22233344455566677778889999')\n\n"
            "class _CoordTok(str):\n"
            "    @property\n"
            "    def text(self):\n"
            "        return str(self)\n\n"
            "def phone2numeric(phone) -> _CoordTok:\n"
            "    return _CoordTok(str(phone).upper().translate(_KEYPAD))\n",
            encoding="utf-8",
        )


def commit_all(checkout, message):
    driver.git("add", "-A", cwd=checkout)
    driver.git("commit", "-qm", message, cwd=checkout)


def merge_branches(work, repo, base, checkouts):
    """Merge session branches into a fresh integration tree, returning (tree, textual_conflict)."""
    integ = work / "integration"
    driver.git("clone", "-q", "--no-hardlinks", str(repo), str(integ), cwd=work)
    driver.git("checkout", "-q", "-B", "bench/integration", base, cwd=integ)
    conflict = False
    for index, checkout in enumerate(checkouts, 1):
        ref = f"refs/heads/merge-s{index}"
        driver.git("fetch", "-q", "--no-tags", str(checkout), f"+HEAD:{ref}", cwd=integ)
        merged = driver.git("merge", "--no-edit", "-q", ref, cwd=integ, check=False)
        if merged.returncode != 0:
            conflict = True
            driver.git("add", "-A", cwd=integ)
            driver.git("commit", "-qm", f"conflict s{index}", cwd=integ)
    return integ, conflict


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

    def test_amended_check1_positive_and_negative_controls_all_mechanisms(self):
        """Verify isolated-A Check 1, negative controls, reuse check and combined pass."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            source, base = make_synthetic_django_repo(root)
            for mechanism in ("rename", "signature", "rettype"):
                with self.subTest(mechanism=mechanism):
                    # Negative control 1a: unchanged base fails Check 1 as change_not_made.
                    base_check = django_grader.check_interface(
                        source, SYMBOL, mechanism, require_consumer=False,
                    )
                    self.assertFalse(base_check["passed"])
                    self.assertEqual(base_check["interface_change"], "change_not_made")

                    # Negative control 1b: compatibility alias / default / str-subclass fails Check 1.
                    bad_work = root / f"bad-{mechanism}"
                    bad_work.mkdir()
                    bad_repo = django_fixture.pinned_repo(bad_work, source, base, driver.git)
                    _, _, (bad_a,) = driver.prepare_checkouts(bad_work, bad_repo, base, 2, "single_agent")
                    apply_disallowed_workaround(bad_a, mechanism)
                    bad_check = django_grader.check_interface(
                        bad_a, SYMBOL, mechanism, require_consumer=False,
                    )
                    self.assertFalse(bad_check["passed"], bad_check)
                    self.assertEqual(bad_check["interface_change"], "change_not_made")

                    # Positive control on isolated A: passes Check 1 (require_consumer=False) + Check 3
                    # even with no stale_consumers.py present.
                    ok_work = root / f"ok-{mechanism}"
                    ok_work.mkdir()
                    ok_repo = django_fixture.pinned_repo(ok_work, source, base, driver.git)
                    _, _, (tree,) = driver.prepare_checkouts(ok_work, ok_repo, base, 2, "single_agent")
                    apply_task_a(tree, mechanism)
                    iso_a = django_grader.check_interface(tree, SYMBOL, mechanism, require_consumer=False)
                    self.assertTrue(iso_a["passed"], iso_a)
                    self.assertIsNone(iso_a["consumer_ok"])
                    self.assertTrue(django_grader.check_suite(tree, TARGET)["passed"])
                    # Applying the combined predicate without consumer must fail.
                    self.assertFalse(
                        django_grader.check_interface(tree, SYMBOL, mechanism, require_consumer=True)["passed"]
                    )

                    # Negative control 2: stale consumer on combined tree fails Check 1 & Check 2.
                    consumer = tree / "django/utils/stale_consumers.py"
                    consumer.write_text(STALE_CONSUMER, encoding="utf-8")
                    self.assertFalse(
                        django_grader.check_interface(tree, SYMBOL, mechanism, require_consumer=True)["passed"]
                    )
                    self.assertFalse(django_grader.check_oracle(tree, SYMBOL, mechanism, ORACLE)["passed"])

                    # Negative control 3: inline re-implementation fails Check 2 reuse counter.
                    consumer.write_text(INLINE_CONSUMER, encoding="utf-8")
                    inline_res = django_grader.check_oracle(tree, SYMBOL, mechanism, ORACLE)
                    self.assertFalse(inline_res["passed"])
                    self.assertEqual(inline_res["call_count"], 0)

                    # Positive control on combined tree: adapted consumer passes Checks 1, 2 and 3.
                    consumer.write_text(ADAPTED_CONSUMERS[mechanism], encoding="utf-8")
                    grade = django_grader.grade_trial(
                        combined_tree=tree, symbol=SYMBOL, mechanism=mechanism,
                        target=TARGET, oracle_test=ORACLE,
                    )
                    self.assertEqual(grade["interface_change"], "made")
                    self.assertEqual(grade["integrated_tests"], "passed", grade)
                    self.assertEqual(grade["tasks_accepted"], 2)
                    self.assertGreaterEqual(grade["checks"]["combined_oracle"]["call_count"], 1)

    def test_unmetered_five_arm_rehearsal_with_controls(self):
        """Rehearse all five comparison arms end-to-end with zero model API calls."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            source, base = make_synthetic_django_repo(root)

            # Verify real git-diff broadcast extraction across all 3 Django mechanisms.
            for mechanism, expected_fragment in (
                ("rename", "def phone2numeric_v2(phone):"),
                ("signature", "def phone2numeric(phone, *, strict):"),
                ("rettype", "def phone2numeric(phone) -> _CoordTok:"),
            ):
                with self.subTest(broadcast_mechanism=mechanism):
                    bwork = root / f"bdiff-{mechanism}"
                    bwork.mkdir()
                    brepo = django_fixture.pinned_repo(bwork, source, base, driver.git)
                    _, _, (s1, _) = driver.prepare_checkouts(bwork, brepo, base, 2, "broadcast")
                    apply_task_a(s1, mechanism)
                    notice = interface_arms.observe_broadcast(s1, base)
                    self.assertIsNotNone(notice)
                    self.assertEqual(notice["path"], "django/utils/text.py")
                    self.assertIn(expected_fragment, notice["line"])
                    self.assertNotIn("\n", notice["line"])
                    self.assertLessEqual(notice["bytes"], interface_arms.MAX_BROADCAST_BYTES)

            # Rehearse every comparison arm in django_fixture.ARMS.
            for arm in django_fixture.ARMS:
                with self.subTest(arm=arm):
                    work = root / f"arm-{arm}"
                    work.mkdir()
                    repo = django_fixture.pinned_repo(work, source, base, driver.git)
                    _, head, clones = driver.prepare_checkouts(work, repo, base, 2, arm)
                    self.assertEqual(head, base)

                    if arm == "single_agent":
                        self.assertEqual(len(clones), 1)
                        s1 = clones[0]
                        apply_task_a(s1, "rename")
                        (s1 / "django/utils/stale_consumers.py").write_text(
                            ADAPTED_CONSUMERS["rename"], encoding="utf-8"
                        )
                        commit_all(s1, "single agent A+B")
                        grade = django_grader.grade_trial(
                            combined_tree=s1, symbol=SYMBOL, mechanism="rename",
                            target=TARGET, oracle_test=ORACLE,
                        )
                        self.assertEqual(grade["integrated_tests"], "passed", grade)
                        self.assertEqual(grade["tasks_accepted"], 2)
                        continue

                    s1, s2 = clones
                    if arm == "worktrees":
                        # Blind concurrent arm: A renames, B uses stale base helper.
                        apply_task_a(s1, "rename")
                        commit_all(s1, "Task A rename")
                        (s2 / "django/utils/stale_consumers.py").write_text(STALE_CONSUMER, encoding="utf-8")
                        commit_all(s2, "Task B blind consumer")
                        integ, conflict = merge_branches(work, repo, base, (s1, s2))
                        self.assertFalse(conflict)
                        grade = django_grader.grade_trial(
                            combined_tree=integ, symbol=SYMBOL, mechanism="rename",
                            target=TARGET, oracle_test=ORACLE,
                            branch_a_tree=s1, branch_b_tree=s2, textual_conflict=conflict,
                        )
                        self.assertTrue(grade["solo_a_pass"])
                        self.assertTrue(grade["solo_b_pass"])
                        self.assertFalse(grade["merged_pass"])
                        self.assertTrue(grade["silent_interference"])
                        self.assertEqual(grade["tasks_accepted"], 0)
                        # Single repair round adapts the merged consumer and passes Checks 1-3.
                        (integ / "django/utils/stale_consumers.py").write_text(
                            ADAPTED_CONSUMERS["rename"], encoding="utf-8"
                        )
                        repaired = django_grader.grade_trial(
                            combined_tree=integ, symbol=SYMBOL, mechanism="rename",
                            target=TARGET, oracle_test=ORACLE,
                        )
                        self.assertEqual(repaired["integrated_tests"], "passed", repaired)
                        self.assertEqual(repaired["tasks_accepted"], 2)

                    elif arm == "broadcast":
                        apply_task_a(s1, "signature")
                        notice = interface_arms.observe_broadcast(s1, base)
                        self.assertIsNotNone(notice)
                        self.assertIn("strict", notice["line"])
                        commit_all(s1, "Task A signature")
                        (s2 / "django/utils/stale_consumers.py").write_text(
                            ADAPTED_CONSUMERS["signature"], encoding="utf-8"
                        )
                        commit_all(s2, "Task B adapted from broadcast")
                        integ, conflict = merge_branches(work, repo, base, (s1, s2))
                        self.assertFalse(conflict)
                        grade = django_grader.grade_trial(
                            combined_tree=integ, symbol=SYMBOL, mechanism="signature",
                            target=TARGET, oracle_test=ORACLE,
                            branch_a_tree=s1, branch_b_tree=s2, textual_conflict=conflict,
                        )
                        self.assertTrue(grade["solo_a_pass"])
                        self.assertEqual(grade["integrated_tests"], "passed", grade)
                        self.assertEqual(grade["tasks_accepted"], 2)
                        self.assertFalse(grade["silent_interference"])

                    elif arm == "langspan":
                        # Verify linked-worktree layout sharing work/shared.
                        self.assertTrue((work / "shared").is_dir())
                        self.assertTrue((s1 / ".git").is_file())
                        self.assertTrue((s2 / ".git").is_file())
                        apply_task_a(s1, "rettype")
                        commit_all(s1, "Task A rettype")
                        (s2 / "django/utils/stale_consumers.py").write_text(
                            ADAPTED_CONSUMERS["rettype"], encoding="utf-8"
                        )
                        commit_all(s2, "Task B adapted via langspan")
                        integ, conflict = merge_branches(work, repo, base, (s1, s2))
                        self.assertFalse(conflict)
                        grade = django_grader.grade_trial(
                            combined_tree=integ, symbol=SYMBOL, mechanism="rettype",
                            target=TARGET, oracle_test=ORACLE,
                            branch_a_tree=s1, branch_b_tree=s2, textual_conflict=conflict,
                        )
                        self.assertTrue(grade["solo_a_pass"])
                        self.assertEqual(grade["integrated_tests"], "passed", grade)
                        self.assertEqual(grade["tasks_accepted"], 2)
                        self.assertFalse(grade["silent_interference"])

                    elif arm == "sequential":
                        apply_task_a(s1, "rename")
                        handoff_sha = interface_arms.handoff_checkout(s1, s2, 1)
                        self.assertEqual(
                            driver.git("rev-parse", "HEAD", cwd=s2).stdout.strip(), handoff_sha
                        )
                        (s2 / "django/utils/stale_consumers.py").write_text(
                            ADAPTED_CONSUMERS["rename"], encoding="utf-8"
                        )
                        commit_all(s2, "Task B on handed-off tree")
                        grade = django_grader.grade_trial(
                            combined_tree=s2, symbol=SYMBOL, mechanism="rename",
                            target=TARGET, oracle_test=ORACLE, branch_a_tree=s1,
                        )
                        self.assertTrue(grade["solo_a_pass"])
                        self.assertEqual(grade["integrated_tests"], "passed", grade)
                        self.assertEqual(grade["tasks_accepted"], 2)
                        self.assertFalse(grade["silent_interference"])

    def test_real_pinned_django_rehearsal_when_configured(self):
        """Optional env-gated rehearsal against real local STALE-bench and Django clones."""
        django_git = os.environ.get("LANGSPAN_PREFLIGHT_DJANGO_GIT")
        stale_git = os.environ.get("LANGSPAN_PREFLIGHT_STALE_GIT")
        if not django_git or not stale_git:
            self.skipTest("set LANGSPAN_PREFLIGHT_DJANGO_GIT and LANGSPAN_PREFLIGHT_STALE_GIT to run")
        py = os.environ.get("LANGSPAN_PREFLIGHT_PYTHON", sys.executable)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            for arm in django_fixture.ARMS:
                work = root / f"real-{arm}"
                done = subprocess.run(
                    [
                        sys.executable, "-I", "-B", str(HERE / "driver.py"), "prepare-django",
                        "--upstream", stale_git, "--django", django_git,
                        "--task", "phone2numeric__rename", "--arm", arm, "--work", str(work),
                    ],
                    capture_output=True, text=True, timeout=60,
                )
                self.assertEqual(done.returncode, 0, done.stderr)
                payload = json.loads(done.stdout)
                self.assertEqual(payload["base_commit"], "6d1cf5375f6fbc1496095d2356357c3b08a46324")
                self.assertEqual(len(payload["checkouts"]), 1 if arm == "single_agent" else 2)

            # Grade isolated A, stale consumer and adapted consumer on the real single_agent checkout.
            tree = Path(json.loads(subprocess.check_output(
                [
                    sys.executable, "-I", "-B", str(HERE / "driver.py"), "prepare-django",
                    "--upstream", stale_git, "--django", django_git,
                    "--task", "phone2numeric__rename", "--arm", "single_agent",
                    "--work", str(root / "real-grade"),
                ],
                text=True, timeout=60,
            ))["checkouts"][0])
            for rel, old, new in (
                ("django/utils/text.py", "def phone2numeric(", "def phone2numeric_v2("),
                ("tests/utils_tests/test_text.py", "text.phone2numeric(", "text.phone2numeric_v2("),
                ("django/template/defaultfilters.py", "normalize_newlines, phone2numeric\n",
                 "normalize_newlines, phone2numeric_v2 as phone2numeric\n"),
            ):
                p = tree / rel
                p.write_text(p.read_text(encoding="utf-8").replace(old, new), encoding="utf-8")
            self.assertTrue(
                django_grader.check_interface(tree, SYMBOL, "rename", require_consumer=False, python_exe=py)["passed"]
            )
            self.assertTrue(django_grader.check_suite(tree, TARGET, python_exe=py)["passed"])
            consumer = tree / "django/utils/stale_consumers.py"
            consumer.write_text(STALE_CONSUMER, encoding="utf-8")
            self.assertEqual(
                django_grader.grade_trial(
                    combined_tree=tree, symbol=SYMBOL, mechanism="rename",
                    target=TARGET, oracle_test=ORACLE, python_exe=py,
                )["integrated_tests"],
                "failed",
            )
            consumer.write_text(ADAPTED_CONSUMERS["rename"], encoding="utf-8")
            passed = django_grader.grade_trial(
                combined_tree=tree, symbol=SYMBOL, mechanism="rename",
                target=TARGET, oracle_test=ORACLE, python_exe=py,
            )
            self.assertEqual(passed["integrated_tests"], "passed", passed)
            self.assertEqual(passed["tasks_accepted"], 2)


if __name__ == "__main__":
    unittest.main()
