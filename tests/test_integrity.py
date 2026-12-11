"""Unit tests for scripts/test-integrity.py diff and --json output.

TestIntegrityWithoutParser runs everywhere; TestIntegrityDiff needs the parse engine's venv
(`python3 -I -B scripts/test-integrity.py setup`) and skips without it, unless
LANGSPAN_TEST_INTEGRITY_REQUIRE_VENV=1 (CI's Linux test shards), where a missing venv fails it.
"""

import contextlib
import io
import json
import os
from pathlib import Path
import platform
import runpy
import shutil
import subprocess
import sys
import sysconfig
import tempfile
import time
import types
import unittest
from unittest import mock


REPO_ROOT = Path(__file__).resolve().parents[1]
SCRIPT = REPO_ROOT / "scripts" / "test-integrity.py"
TIER1 = REPO_ROOT / "tools" / "gate-checks" / "src" / "cmd" / "tier1.rs"
GATE_CHECKS = REPO_ROOT / "scripts" / "gate-checks.sh"


def parse_venv():
    common = subprocess.run(
        ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    ).stdout.strip()
    venv = Path(os.environ.get("LANGSPAN_TEST_INTEGRITY_VENV") or Path(common) / "langspan" / "test-integrity-venv")
    return venv if common and (venv / "bin" / "python").exists() else None


VENV = parse_venv()
NO_VENV = "no parse engine venv; run `python3 -I -B scripts/test-integrity.py setup`"
REQUIRE_VENV = os.environ.get("LANGSPAN_TEST_INTEGRITY_REQUIRE_VENV") == "1"


class Fixture(unittest.TestCase):
    """A repository with one Rust test, two test files, a golden file and a workflow."""

    parser = False

    def setUp(self):
        self._dir = tempfile.TemporaryDirectory(prefix="ls-test-integrity-")
        self.addCleanup(self._dir.cleanup)
        self.repo = Path(self._dir.name)
        self.env = {
            **os.environ,
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
            "LANGSPAN_TEST_INTEGRITY_VENV": str(VENV if self.parser else self.repo / "no-venv"),
        }
        self.env.pop("LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE", None)
        self.git("init", "-q", "-b", "trunk")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.org")
        self.write(
            "src/lib.rs",
            "#[test]\nfn keeps_check() {\n    assert_eq!(1, 1);\n}\n",
        )
        self.write("tests/deleted.rs", "#[test]\nfn gone() {}\n")
        self.write("tests/renamed.rs", "#[test]\nfn moved() {}\n")
        self.write("tests/golden/sample.txt", "before\n")
        self.write(".github/workflows/ci.yml", "name: CI\n")
        self.base = self.commit("base")

    def git(self, *args):
        return subprocess.check_output(
            ["git", *args], cwd=self.repo, env=self.env, text=True, timeout=15
        ).strip()

    def write(self, rel, text):
        path = self.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-qm", message)
        return self.git("rev-parse", "HEAD")

    def run_integrity(self, *args, env=None):
        return subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPT), *args],
            cwd=self.repo,
            env={**self.env, **(env or {})},
            capture_output=True,
            text=True,
            timeout=15,
        )

    @contextlib.contextmanager
    def in_repo(self):
        """Run in-process code in the fixture repository with the fixture's venv setting."""
        old_cwd, old_venv = os.getcwd(), os.environ.get("LANGSPAN_TEST_INTEGRITY_VENV")
        os.chdir(self.repo)
        os.environ["LANGSPAN_TEST_INTEGRITY_VENV"] = self.env["LANGSPAN_TEST_INTEGRITY_VENV"]
        try:
            yield
        finally:
            os.chdir(old_cwd)
            if old_venv is None:
                os.environ.pop("LANGSPAN_TEST_INTEGRITY_VENV")
            else:
                os.environ["LANGSPAN_TEST_INTEGRITY_VENV"] = old_venv

    def tier1_record(self, base):
        env = dict(os.environ)
        env["LANGSPAN_TEST_INTEGRITY_VENV"] = self.env["LANGSPAN_TEST_INTEGRITY_VENV"]
        built = os.environ.get("LANGSPAN_GATE_CHECKS_BINARY")
        command = [built] if built else ["bash", str(GATE_CHECKS)]
        env["LANGSPAN_GATE_CHECKS_POLICY"] = str(REPO_ROOT)
        result = subprocess.run(
            command + ["tier1", "--integrity-record", base],
            cwd=self.repo, env=env, capture_output=True, text=True, check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        line = result.stdout.rstrip("\n")
        self.assertTrue(line, result.stderr)
        self.assertNotIn("\n", line)
        return json.loads(line)


class TestIntegrityWithoutParser(Fixture):
    """Cases that need no parser: argument errors, the missing-venv error, fence, approval, merge groups."""

    def test_invalid_diff_arguments_exit_two_without_traceback(self):
        for bad_args in [
            ("diff", "--json"),
            ("diff", "--base"),
            ("diff", "--unknown"),
            ("diff", "--engine"),
            ("diff", "--engine", "regex"),
        ]:
            with self.subTest(args=bad_args):
                result = self.run_integrity(*bad_args)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertNotIn("Traceback", result.stderr)

    def test_a_missing_parser_is_an_error_that_names_the_setup_command(self):
        self.write("src/lib.rs", "fn keeps_check() {}\n")
        head = self.commit("remove test and assertion")
        out_json = self.repo / "error.json"
        runs = {
            "plain": self.run_integrity("diff", "--base", self.base),
            "json": self.run_integrity("diff", "--base", self.base, "--json", str(out_json)),
            "require_parse": self.run_integrity("diff", "--base", self.base, "--require-parse"),
            "env_require_parse": self.run_integrity(
                "diff", "--base", self.base, env={"LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE": "1"}
            ),
            "deadline_0": self.run_integrity("diff", "--base", self.base, "--deadline", "0"),
        }
        for alias in ("parse", "auto", "both"):
            runs[f"engine_{alias}"] = self.run_integrity("diff", "--base", self.base, "--engine", alias)
        for label, res in runs.items():
            with self.subTest(label):
                self.assertEqual(res.returncode, 2, res.stdout + res.stderr)
                self.assertEqual(res.stdout, "")
                self.assertIn("parse engine unavailable", res.stderr)
                self.assertIn("python3 -I -B scripts/test-integrity.py setup", res.stderr)
                self.assertNotIn("Traceback", res.stderr)
        data = json.loads(out_json.read_text(encoding="utf-8"))
        self.assertEqual((data["base"], data["head"], data["findings"]), (self.base, head, []))
        self.assertIn("parse engine unavailable", data["error"])
        self.assertIn("scripts/test-integrity.py setup", data["error"])

    def test_the_retired_text_engine_is_refused(self):
        self.write("src/lib.rs", "fn keeps_check() {}\n")
        self.commit("remove test and assertion")
        for args in (("--engine", "text"), ("--engine", "text", "--require-parse")):
            with self.subTest(args=args):
                res = self.run_integrity("diff", "--base", self.base, *args)
                self.assertEqual(res.returncode, 2, res.stdout + res.stderr)
                self.assertEqual(res.stdout, "")
                self.assertIn("the text engine was retired", res.stderr)
                self.assertNotIn("Traceback", res.stderr)

    def test_land_tier1_records_a_missing_parser_as_a_non_blocking_error(self):
        self.write(".github/workflows/ci.yml", "name: Changed\n")
        self.commit("touch workflow")
        for base in (self.base, "refs/does-not-exist"):
            with self.subTest(base=base):
                record = self.tier1_record(base)
                self.assertEqual(record["event"], "test-integrity")
                self.assertIn("error", record)
                self.assertNotIn("findings", record)
        self.assertIn("parse engine unavailable", self.tier1_record(self.base)["error"])

    def test_land_tier1_never_requires_the_parse_engine(self):
        source = TIER1.read_text(encoding="utf-8")
        self.assertNotIn("--require-parse", source)
        self.assertNotIn("--engine", source)

    def test_without_a_deadline_flag_the_parse_engine_gets_a_cold_ci_budget(self):
        parse_diff_args = runpy.run_path(str(SCRIPT))["parse_diff_args"]
        self.assertEqual(parse_diff_args(["--base", "x"])[3], 60.0)
        self.assertEqual(parse_diff_args(["--base", "x", "--deadline", "1.5"])[3], 1.5)

    def test_sample_without_the_parser_exits_two(self):
        self.write("src/lib.rs", "#[test]\nfn keeps_check() {\n}\n")
        self.commit("drop an assertion")
        out = self.repo / "sample.json"
        res = self.run_integrity("sample", str(out), "--count", "5", "--rev", "HEAD")
        self.assertEqual(res.returncode, 2, res.stdout + res.stderr)
        self.assertIn("parse engine unavailable", res.stderr)
        self.assertFalse(out.exists())

    def test_sample_labels_load_with_or_without_the_retired_third_column(self):
        load_labels = runpy.run_path(str(SCRIPT))["load_labels"]
        labels = self.repo / "labels.txt"
        for content, expected in (
            ("abc\tnoise\n# comment\ndef\tgenuine\tnoise\n", {"abc": "noise", "def": "genuine"}),
            (json.dumps({"abc": "benign", "def": {"label": "noise", "text_only": "genuine"}}),
             {"abc": "benign", "def": "noise"}),
        ):
            with self.subTest(content=content):
                labels.write_text(content, encoding="utf-8")
                self.assertEqual(load_labels(str(labels)), expected)
        for bad in ("abc\tmaybe\n", "abc\n", json.dumps({"abc": {"text_only": "noise"}})):
            with self.subTest(bad=bad):
                labels.write_text(bad, encoding="utf-8")
                with self.assertRaises(ValueError):
                    load_labels(str(labels))


    def test_fence_escapes_backtick_runs_in_findings(self):
        plain = self.repo / "plain.txt"
        plain.write_text("test-integrity: removed test in src/lib.rs: #[test]\n", encoding="utf-8")
        res_plain = self.run_integrity("fence", str(plain))
        self.assertEqual(res_plain.returncode, 0, res_plain.stderr)
        self.assertTrue(res_plain.stdout.startswith("```text\n"), res_plain.stdout)
        self.assertTrue(res_plain.stdout.endswith("\n```\n"), res_plain.stdout)
        self.assertIn("#[test]", res_plain.stdout)

        tricky = self.repo / "tricky.txt"
        body = (
            'test-integrity: removed assertion in src/lib.rs: assert_eq!(s, "```");\n'
            'test-integrity: removed assertion in src/lib.rs: assert_eq!(t, "````");\n'
        )
        tricky.write_text(body, encoding="utf-8")
        res_tricky = self.run_integrity("fence", str(tricky))
        self.assertEqual(res_tricky.returncode, 0, res_tricky.stderr)
        lines = res_tricky.stdout.splitlines()
        self.assertEqual(lines[0], "`````text", res_tricky.stdout)
        self.assertEqual(lines[-1], "`````", res_tricky.stdout)
        self.assertEqual("\n".join(lines[1:-1]) + "\n", body)

    def test_approval_requires_human_non_author_approved_review_on_current_head(self):
        head = "a" * 40
        other = "b" * 40
        reviews_file = self.repo / "reviews.json"

        def check(reviews):
            reviews_file.write_text(json.dumps(reviews), encoding="utf-8")
            return self.run_integrity(
                "approval",
                "--head-sha",
                head,
                "--author",
                "alice",
                "--reviews-json",
                str(reviews_file),
            )

        self.assertEqual(check([]).returncode, 1)
        self.assertEqual(
            check([{
                "state": "APPROVED",
                "commit_id": head,
                "author_association": "OWNER",
                "user": {"login": "bot-reviewer", "type": "Bot"},
            }]).returncode,
            1,
        )
        self.assertEqual(
            check([{
                "state": "APPROVED",
                "commit_id": head,
                "author_association": "OWNER",
                "user": {"login": "Alice", "type": "User"},
            }]).returncode,
            1,
        )
        self.assertEqual(
            check([{
                "state": "APPROVED",
                "commit_id": other,
                "author_association": "COLLABORATOR",
                "user": {"login": "bob", "type": "User"},
            }]).returncode,
            1,
        )
        self.assertEqual(
            check([{
                "state": "DISMISSED",
                "commit_id": head,
                "author_association": "COLLABORATOR",
                "user": {"login": "bob", "type": "User"},
            }]).returncode,
            1,
        )
        self.assertEqual(
            check([
                {
                    "state": "APPROVED",
                    "commit_id": head,
                    "author_association": "COLLABORATOR",
                    "user": {"login": "bob", "type": "User"},
                },
                {
                    "state": "CHANGES_REQUESTED",
                    "commit_id": head,
                    "author_association": "COLLABORATOR",
                    "user": {"login": "bob", "type": "User"},
                },
            ]).returncode,
            1,
        )

        ok = check([
            {
                "state": "APPROVED",
                "commit_id": head,
                "author_association": "COLLABORATOR",
                "user": {"login": "bob", "type": "User"},
            },
            {
                "state": "COMMENTED",
                "commit_id": head,
                "author_association": "COLLABORATOR",
                "user": {"login": "bob", "type": "User"},
            },
        ])
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertIn("bob", ok.stdout)

        reapproved = check([
            {
                "state": "DISMISSED",
                "commit_id": head,
                "author_association": "MEMBER",
                "user": {"login": "bob", "type": "User"},
            },
            {
                "state": "APPROVED",
                "commit_id": head,
                "author_association": "MEMBER",
                "user": {"login": "bob", "type": "User"},
            },
        ])
        self.assertEqual(reapproved.returncode, 0, reapproved.stderr)

        paginated = check([
            [{
                "state": "COMMENTED",
                "commit_id": head,
                "author_association": "OWNER",
                "user": {"login": "carol", "type": "User"},
            }],
            [{
                "state": "APPROVED",
                "commit_id": head,
                "author_association": "OWNER",
                "user": {"login": "dave", "type": "User"},
            }],
        ])
        self.assertEqual(paginated.returncode, 0, paginated.stderr)
        self.assertIn("dave", paginated.stdout)

        bad = self.run_integrity("approval", "--head-sha", head)
        self.assertEqual(bad.returncode, 2)
        self.assertNotIn("Traceback", bad.stderr)

    def test_approval_requires_collaborator_author_association(self):
        head = "c" * 40
        reviews_file = self.repo / "assoc-reviews.json"

        def check(reviews):
            reviews_file.write_text(json.dumps(reviews), encoding="utf-8")
            return self.run_integrity(
                "approval",
                "--head-sha",
                head,
                "--author",
                "alice",
                "--reviews-json",
                str(reviews_file),
            )

        for rejected in ("NONE", "CONTRIBUTOR", "FIRST_TIME_CONTRIBUTOR", "", None):
            with self.subTest(rejected=rejected):
                review = {
                    "state": "APPROVED",
                    "commit_id": head,
                    "user": {"login": "outsider", "type": "User"},
                }
                if rejected is not None:
                    review["author_association"] = rejected
                res = check([review])
                self.assertEqual(res.returncode, 1, res.stdout + res.stderr)

        for accepted in ("COLLABORATOR", "MEMBER", "OWNER"):
            with self.subTest(accepted=accepted):
                res = check([{
                    "state": "APPROVED",
                    "commit_id": head,
                    "author_association": accepted,
                    "user": {"login": "reviewer", "type": "User"},
                }])
                self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
                self.assertIn("reviewer", res.stdout)

                as_author = check([{
                    "state": "APPROVED",
                    "commit_id": head,
                    "author_association": accepted,
                    "user": {"login": "alice", "type": "User"},
                }])
                self.assertEqual(as_author.returncode, 1)

                as_bot = check([{
                    "state": "APPROVED",
                    "commit_id": head,
                    "author_association": accepted,
                    "user": {"login": "helper[bot]", "type": "User"},
                }])
                self.assertEqual(as_bot.returncode, 1)

    def test_merge_group_pr_parses_queue_head_ref(self):
        for ref, expected in [
            ("refs/heads/gh-readonly-queue/main/pr-42-deadbeef1234", "42"),
            ("gh-readonly-queue/release/1.0/pr-999-0123456789abcdef", "999"),
        ]:
            with self.subTest(ref=ref):
                res = self.run_integrity("merge-group-pr", ref)
                self.assertEqual(res.returncode, 0, res.stderr)
                self.assertEqual(res.stdout.strip(), expected)

        for bad_ref in [
            "refs/heads/main",
            "refs/heads/gh-readonly-queue/main/not-a-pr",
            "",
        ]:
            with self.subTest(bad_ref=bad_ref):
                res = self.run_integrity("merge-group-pr", bad_ref)
                self.assertEqual(res.returncode, 1)

    def test_merge_group_pr_rejects_multi_pr_group(self):
        self.write("src/pr1.rs", "pub fn one() {}\n")
        one_pr = self.commit("pr 42")
        self.write("src/pr2.rs", "pub fn two() {}\n")
        two_prs = self.commit("pr 43")

        ok = self.run_integrity(
            "merge-group-pr",
            "refs/heads/gh-readonly-queue/main/pr-42-deadbeef1234",
            "--base",
            self.base,
            "--head",
            one_pr,
        )
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertEqual(ok.stdout.strip(), "42")

        multi = self.run_integrity(
            "merge-group-pr",
            "refs/heads/gh-readonly-queue/main/pr-43-deadbeef1234",
            "--base",
            self.base,
            "--head",
            two_prs,
        )
        self.assertEqual(multi.returncode, 1, multi.stdout + multi.stderr)
        self.assertIn("2", multi.stderr)
        self.assertIn("single-PR", multi.stderr)

        empty = self.run_integrity(
            "merge-group-pr",
            "refs/heads/gh-readonly-queue/main/pr-42-deadbeef1234",
            "--base",
            self.base,
            "--head",
            self.base,
        )
        self.assertEqual(empty.returncode, 1, empty.stdout + empty.stderr)

        self.git("checkout", "-qb", "feature", self.base)
        self.write("src/f1.rs", "pub fn a() {}\n")
        self.commit("feature commit 1")
        self.write("src/f2.rs", "pub fn b() {}\n")
        self.commit("feature commit 2")
        self.git("checkout", "-q", self.base)
        self.git("merge", "--no-ff", "-qm", "Merge PR #44", "feature")
        single_pr_merge_commit = self.git("rev-parse", "HEAD")

        merged_ok = self.run_integrity(
            "merge-group-pr",
            "refs/heads/gh-readonly-queue/main/pr-44-deadbeef1234",
            "--base",
            self.base,
            "--head",
            single_pr_merge_commit,
        )
        self.assertEqual(merged_ok.returncode, 0, merged_ok.stderr)
        self.assertEqual(merged_ok.stdout.strip(), "44")

        bad = self.run_integrity("merge-group-pr", "refs/heads/gh-readonly-queue/main/pr-42-deadbeef1234", "--base")
        self.assertEqual(bad.returncode, 2)
        self.assertNotIn("Traceback", bad.stderr)


@unittest.skipIf(VENV is None and not REQUIRE_VENV, NO_VENV)
class TestIntegrityDiff(Fixture):
    """Diff cases on the parse engine."""

    parser = True

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        if VENV is None:
            raise AssertionError(f"LANGSPAN_TEST_INTEGRITY_REQUIRE_VENV=1, but there is {NO_VENV}")

    def test_clean_diff_writes_empty_json_and_exits_zero(self):
        self.write("src/other.rs", "pub fn ok() -> usize { 1 }\n")
        self.write("tests/golden/added.txt", "new golden\n")
        head = self.commit("non-weakening addition")
        out_json = self.repo / "findings.json"

        plain = self.run_integrity("diff", "--base", self.base)
        with_json = self.run_integrity(
            "diff", "--base", self.base, "--json", str(out_json)
        )

        self.assertEqual(plain.returncode, 0, plain.stderr)
        self.assertEqual(with_json.returncode, 0, with_json.stderr)
        self.assertEqual(with_json.stdout, plain.stdout)
        self.assertIn(
            f"test-integrity: no test, assertion, golden file or test selection removed or weakened since {self.base[:10]}",
            with_json.stdout,
        )
        data = json.loads(out_json.read_text(encoding="utf-8"))
        self.assertEqual(
            data,
            {"base": self.base, "head": head, "findings": [], "engine": "parse", "parse_verdict": [],
             "renamed_tests": []},
        )

    def test_flagged_diff_writes_structured_json_and_keeps_text_and_exit_one(self):
        (self.repo / "tests/deleted.rs").unlink()
        self.git("mv", "tests/renamed.rs", "tests/moved.rs")
        self.write("tests/golden/sample.txt", "after\n")
        self.write(".github/workflows/ci.yml", "name: Changed\n")
        self.write(
            "src/lib.rs",
            "#[ignore = \"later\"]\nfn keeps_check() {\n}\n",
        )
        head = self.commit("flag every finding kind")
        out_json = self.repo / "findings.json"

        plain = self.run_integrity("diff", "--base", self.base)
        with_json = self.run_integrity(
            "diff", "--json", str(out_json), "--base", self.base
        )

        self.assertEqual(plain.returncode, 1, plain.stderr)
        self.assertEqual(with_json.returncode, 1, with_json.stderr)
        self.assertEqual(with_json.stdout, plain.stdout)

        data = json.loads(out_json.read_text(encoding="utf-8"))
        self.assertEqual(data["base"], self.base)
        self.assertEqual(data["head"], head)
        self.assertEqual(data["engine"], "parse")
        findings = data["findings"]
        self.assertEqual(data["parse_verdict"], findings)
        by_kind_path = {(item["kind"], item["path"]): item for item in findings}
        self.assertEqual(
            {item["kind"] for item in findings},
            {
                "deleted_test_file",
                "renamed_test_file",
                "changed_golden_file",
                "changed_ci_or_selection",
                "removed_test",
                "removed_assertion",
                "new_ignore_marker",
            },
        )
        self.assertIn(("deleted_test_file", "tests/deleted.rs"), by_kind_path)
        self.assertEqual(
            by_kind_path[("renamed_test_file", "tests/renamed.rs")]["detail"],
            "tests/renamed.rs -> tests/moved.rs",
        )
        self.assertIn(("changed_golden_file", "tests/golden/sample.txt"), by_kind_path)
        self.assertIn(("changed_ci_or_selection", ".github/workflows/ci.yml"), by_kind_path)
        self.assertEqual(
            by_kind_path[("removed_test", "src/lib.rs")]["detail"], "#[test]"
        )
        self.assertEqual(
            by_kind_path[("removed_assertion", "src/lib.rs")]["detail"],
            "assert_eq!(1, 1);",
        )
        self.assertIn(
            "#[ignore", by_kind_path[("new_ignore_marker", "src/lib.rs")]["detail"]
        )

        for item in findings:
            self.assertEqual(set(item.keys()), {"kind", "path", "detail"})
            self.assertTrue(item["detail"], f"empty detail for {item}")

    def test_land_tier1_records_findings_as_one_non_blocking_json_line(self):
        self.write(".github/workflows/ci.yml", "name: Changed\n")
        head = self.commit("touch workflow")
        record = self.tier1_record(self.base)
        self.assertEqual(record["event"], "test-integrity")
        self.assertEqual(record["base"], self.base)
        self.assertEqual(record["head"], head)
        self.assertEqual(len(record["findings"]), 1)
        self.assertEqual(record["findings"][0]["kind"], "changed_ci_or_selection")
        self.assertEqual(record["engine"], "parse")
        self.assertEqual(record["parse_verdict"], record["findings"])
        self.assertEqual(record["renamed_tests"], [])

        err_record = self.tier1_record("refs/does-not-exist")
        self.assertEqual(err_record["event"], "test-integrity")
        self.assertIn("error", err_record)

    def test_gitattributes_binary_and_minus_diff_cannot_evade_removed_test_or_assertion(self):
        for rel_attr, content in [
            (".gitattributes", "*.rs binary\n"),
            ("src/.gitattributes", "*.rs -diff\n"),
        ]:
            with self.subTest(attr=rel_attr, content=content.strip()):
                self.git("reset", "--hard", self.base)
                self.git("clean", "-fd")
                self.write(rel_attr, content)
                self.write("src/lib.rs", "fn keeps_check() {}\n")
                self.commit(f"evade with {rel_attr}")
                out_json = self.repo / "evasion.json"

                result = self.run_integrity(
                    "diff", "--base", self.base, "--json", str(out_json)
                )
                self.assertEqual(result.returncode, 1, result.stderr)
                data = json.loads(out_json.read_text(encoding="utf-8"))
                found = {(item["kind"], item["path"]) for item in data["findings"]}
                self.assertIn(("changed_ci_or_selection", rel_attr), found)
                self.assertIn(("removed_test", "src/lib.rs"), found)
                self.assertIn(("removed_assertion", "src/lib.rs"), found)

    def test_non_ascii_quoted_path_flags_removed_test_and_assertion(self):
        rel = "tests/na\u00efve.rs"
        self.write(rel, "#[test]\nfn unicode_case() {\n    assert!(true);\n}\n")
        base_with_unicode = self.commit("add non-ascii test file")

        self.write(rel, "fn unicode_case() {}\n")
        self.commit("remove test and assertion in non-ascii file")
        out_json = self.repo / "unicode-findings.json"

        res = self.run_integrity(
            "diff", "--base", base_with_unicode, "--json", str(out_json)
        )
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        data = json.loads(out_json.read_text(encoding="utf-8"))
        found = {(item["kind"], item["path"]) for item in data["findings"]}
        self.assertIn(("removed_test", rel), found)
        self.assertIn(("removed_assertion", rel), found)

        (self.repo / rel).unlink()
        self.commit("delete non-ascii test file")
        del_json = self.repo / "unicode-deleted.json"
        res_del = self.run_integrity(
            "diff", "--base", base_with_unicode, "--json", str(del_json)
        )
        self.assertEqual(res_del.returncode, 1, res_del.stdout + res_del.stderr)
        del_data = json.loads(del_json.read_text(encoding="utf-8"))
        del_found = {(item["kind"], item["path"]) for item in del_data["findings"]}
        self.assertIn(("deleted_test_file", rel), del_found)

    def test_local_diff_config_cannot_break_parsing(self):
        configs = [
            {"diff.noprefix": "true"},
            {"diff.mnemonicPrefix": "true"},
            {"color.diff": "always"},
            {
                "diff.noprefix": "true",
                "diff.mnemonicPrefix": "true",
                "color.diff": "always",
            },
        ]
        self.write("src/lib.rs", "fn keeps_check() {}\n")
        self.commit("remove test and assertion")
        for cfg in configs:
            with self.subTest(config=cfg):
                for key in ("diff.noprefix", "diff.mnemonicPrefix", "color.diff"):
                    subprocess.run(
                        ["git", "config", "--unset-all", key],
                        cwd=self.repo,
                        env=self.env,
                        capture_output=True,
                        check=False,
                    )
                for key, val in cfg.items():
                    self.git("config", key, val)
                out_json = self.repo / "cfg-findings.json"
                res = self.run_integrity(
                    "diff", "--base", self.base, "--json", str(out_json)
                )
                self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
                data = json.loads(out_json.read_text(encoding="utf-8"))
                found = {(item["kind"], item["path"]) for item in data["findings"]}
                self.assertIn(("removed_test", "src/lib.rs"), found)
                self.assertIn(("removed_assertion", "src/lib.rs"), found)

    def test_quoted_paths_with_escapes_flag_removed_test_and_assertion(self):
        if os.name == "nt":
            self.skipTest("these file names are not valid on Windows")
        for rel in ('tests/space "quoted".rs', 'tests/quote"and\\slash.rs'):
            with self.subTest(rel=rel):
                self.write(rel, "#[test]\nfn spaced() {\n    assert!(true);\n}\n")
                base_with_quoted = self.commit(f"add {rel}")
                self.write(rel, "fn spaced() {}\n")
                self.commit(f"remove test and assertion in {rel}")
                out_json = self.repo / "quoted-findings.json"
                res = self.run_integrity(
                    "diff", "--base", base_with_quoted, "--json", str(out_json)
                )
                self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
                self.assertIn(f"test-integrity: removed test in {rel}: #[test]", res.stdout)
                self.assertIn(
                    f"test-integrity: removed assertion in {rel}: assert!(true);",
                    res.stdout,
                )
                data = json.loads(out_json.read_text(encoding="utf-8"))
                found = {(item["kind"], item["path"]) for item in data["findings"]}
                self.assertIn(("removed_test", rel), found)
                self.assertIn(("removed_assertion", rel), found)

    def test_the_engine_is_named_and_the_old_engine_flags_still_run_it(self):
        self.write("src/lib.rs", "fn keeps_check() {}\n")
        self.commit("remove test and assertion")
        res = self.run_integrity("diff", "--base", self.base)
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        self.assertIn("test-integrity: removed test in src/lib.rs: #[test]", res.stdout)
        self.assertEqual(res.stdout.splitlines()[-1], "test-integrity: engine: parse")
        runs = {
            "require_parse": self.run_integrity("diff", "--base", self.base, "--require-parse"),
            "env_require_parse": self.run_integrity(
                "diff", "--base", self.base, env={"LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE": "1"}
            ),
        }
        for alias in ("parse", "auto", "both"):
            runs[f"engine_{alias}"] = self.run_integrity("diff", "--base", self.base, "--engine", alias)
        for label, other in runs.items():
            with self.subTest(label):
                self.assertEqual(other.returncode, 1, other.stdout + other.stderr)
                self.assertEqual(other.stdout, res.stdout)

    def test_a_parser_other_than_the_pinned_one_is_an_error(self):
        self.write("src/lib.rs", "fn keeps_check() {}\n")
        self.commit("remove test and assertion")
        probe = (
            "import runpy, sys\n"
            "scope = runpy.run_path(sys.argv[1])['diff'].__globals__\n"
            "scope['PINS']['tree-sitter'] = '0.0.1'\n"
            "sys.exit(scope['diff'](sys.argv[2], sys.argv[3]))\n"
        )
        out_json = self.repo / "pinned.json"
        res = subprocess.run(
            [str(VENV / "bin" / "python"), "-I", "-B", "-c", probe, str(SCRIPT), self.base, str(out_json)],
            cwd=self.repo, env=self.env, capture_output=True, text=True, timeout=15,
        )
        self.assertEqual(res.returncode, 2, res.stdout + res.stderr)
        self.assertEqual(res.stdout, "")
        self.assertIn("tree-sitter 0.27.0 is installed, but 0.0.1 is pinned", res.stderr)
        data = json.loads(out_json.read_text(encoding="utf-8"))
        self.assertEqual(data["findings"], [])
        self.assertIn("scripts/test-integrity.py setup", data["error"])

    def test_the_parse_verdict_is_recorded_for_tier1(self):
        self.write(
            "src/lib.rs",
            "#[test]\nfn keeps_check() {\n    assert_eq!(1, 1);\n}\n"
            'const FIXTURE: &str = r#"\n#[test]\nfn inner() {\n    assert!(a());\n}\n"#;\n',
        )
        base = self.commit("string fixture")
        self.write(
            "src/lib.rs",
            "#[test]\nfn keeps_check() {\n    return;\n    assert_eq!(1, 1);\n}\n"
            'const FIXTURE: &str = r#"\nfn inner() {}\n"#;\n',
        )
        self.commit("edit the string and return early")
        out_json = self.repo / "parse.json"
        res = self.run_integrity("diff", "--base", base, "--json", str(out_json))
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        data = json.loads(out_json.read_text(encoding="utf-8"))
        early = {"kind": "removed_assertion", "path": "src/lib.rs", "detail": "assert_eq!(1, 1);"}
        self.assertEqual(data["engine"], "parse")
        self.assertEqual(data["parse_verdict"], [early])
        self.assertEqual(data["findings"], [early])
        self.assertNotIn("engine_warning", data)

        record = self.tier1_record(base)
        for key in ("engine", "findings", "parse_verdict", "renamed_tests"):
            self.assertEqual(record[key], data[key], key)
        self.assertEqual(record.get("engine_warning"), data.get("engine_warning"))
        self.assertNotIn("text_verdict", record)
        self.assertNotIn("disagreements", record)

    def test_a_parse_engine_past_its_deadline_keeps_the_file_level_findings(self):
        self.write("src/lib.rs", "fn keeps_check() {}\n")
        self.write(".github/workflows/ci.yml", "name: Changed\n")
        self.commit("remove test and assertion, touch the workflow")
        out_json = self.repo / "late.json"
        res = self.run_integrity("diff", "--base", self.base, "--deadline", "0", "--json", str(out_json))
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        data = json.loads(out_json.read_text(encoding="utf-8"))
        self.assertEqual(data["engine"], "parse")
        self.assertIsNone(data["parse_verdict"])
        self.assertEqual([(f["kind"], f["path"]) for f in data["findings"]],
                         [("changed_ci_or_selection", ".github/workflows/ci.yml")])
        self.assertIn("parse engine timed out", data["engine_warning"])
        self.assertIn("file-level findings only", data["engine_warning"])
        self.assertIn("parse engine timed out", res.stdout.splitlines()[-1])

    def run_in_process(self, *args, broken=False):
        """Call diff() in this process with the parse engine raising when broken; return (rc, stdout, stderr)."""
        mod = runpy.run_path(str(SCRIPT))
        scope = mod["diff"].__globals__
        if broken:
            def explode(*_):
                raise RuntimeError("parser exploded")
            scope["load_parser"] = lambda: None
            scope["parse_rust_findings"] = explode
        out, err = io.StringIO(), io.StringIO()
        with self.in_repo(), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = scope["diff"](*args)
        return rc, out.getvalue(), err.getvalue()

    def test_a_required_parse_engine_that_does_not_finish_fails_closed(self):
        self.write("src/other.rs", "pub fn ok() {}\n")
        self.commit("clean change")
        out_json = self.repo / "closed.json"
        res = self.run_integrity(
            "diff", "--base", self.base, "--deadline", "0", "--require-parse", "--json", str(out_json)
        )
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        data = json.loads(out_json.read_text(encoding="utf-8"))
        self.assertEqual([f["kind"] for f in data["findings"]], ["parse_engine_incomplete"])
        self.assertIsNone(data["parse_verdict"])
        self.assertIn("failing closed", data["engine_warning"])
        self.assertIn("test-integrity: parse engine incomplete: parse engine timed out", res.stdout)
        env_required = self.run_integrity(
            "diff", "--base", self.base, "--deadline", "0", env={"LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE": "1"}
        )
        self.assertEqual(env_required.returncode, 1, env_required.stdout + env_required.stderr)
        self.assertIn("parse engine incomplete", env_required.stdout)

        relaxed = self.run_integrity("diff", "--base", self.base, "--deadline", "0")
        self.assertEqual(relaxed.returncode, 0, relaxed.stdout + relaxed.stderr)
        self.assertIn("file-level findings only", relaxed.stdout)

        broken_json = self.repo / "broken.json"
        rc, out, _ = self.run_in_process(self.base, str(broken_json), None, True, broken=True)
        self.assertEqual(rc, 1, out)
        self.assertIn("parse engine incomplete: parse engine failed: RuntimeError: parser exploded", out)
        rc, out, _ = self.run_in_process(self.base, str(broken_json), None, False, broken=True)
        self.assertEqual(rc, 0, out)
        self.assertIn("parse engine failed: RuntimeError: parser exploded; file-level findings only", out)
        data = json.loads(broken_json.read_text(encoding="utf-8"))
        self.assertEqual((data["findings"], data["parse_verdict"]), ([], None))

    def test_the_parse_engine_sees_ignore_inside_nested_cfg_attr(self):
        self.write("src/lib.rs", "#[test]\n#[cfg_attr(all(), ignore)]\nfn keeps_check() {\n    assert_eq!(1, 1);\n}\n")
        self.commit("ignore through cfg_attr")
        res = self.run_integrity("diff", "--base", self.base)
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        self.assertIn("test-integrity: new ignore marker in src/lib.rs", res.stdout)

    def test_sample_counts_incomplete_parse_runs_apart(self):
        self.write("src/lib.rs", "#[test]\nfn keeps_check() {\n}\n")
        self.commit("drop an assertion")
        self.write("src/more.rs", "pub fn more() {}\n")
        self.commit("add a file")
        out = self.repo / "sample.json"
        res = self.run_integrity("sample", str(out), "--count", "5", "--rev", "HEAD")
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        data = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual(data["commits"], 2)
        rows = {row["subject"]: row for row in data["rows"]}
        self.assertEqual(rows["drop an assertion"]["parse_verdict"], 1)
        self.assertEqual(rows["add a file"]["parse_verdict"], 0)
        self.assertEqual((data["denominator"], data["parse_incomplete"]), (2, 0))
        self.assertEqual(data["flagged"], 1)
        self.assertEqual(data["parse_flag_rate"], 0.5)
        self.assertIn("parse flags 1", res.stdout)
        late = self.run_integrity("sample", str(out), "--count", "5", "--rev", "HEAD", "--deadline", "0")
        self.assertEqual(late.returncode, 0, late.stdout + late.stderr)
        data = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual((data["denominator"], data["parse_incomplete"]), (0, 2))
        self.assertIsNone(data["parse_flag_rate"])
        self.assertTrue(all(row["parse_verdict"] is None for row in data["rows"]))
        self.assertIn("2 with the parse engine incomplete", late.stdout)

    def test_sample_labels_give_the_noise_rate_and_the_commits_left_to_label(self):
        self.write("src/lib.rs", "#[test]\nfn keeps_check() {\n}\n")
        dropped = self.commit("drop an assertion")
        self.write("src/more.rs", "pub fn more() {}\n")
        self.commit("add a file")
        out = self.repo / "sample.json"
        res = self.run_integrity("sample", str(out), "--count", "5", "--rev", "HEAD", "--deadline", "0")
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        data = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual(data["unlabelled_flagged"], [])
        self.assertEqual(data["criterion_4"], "not met")
        res = self.run_integrity("sample", str(out), "--count", "5", "--rev", "HEAD")
        data = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual((data["raw_flag_rate"], data["noise_rate"]), (0.5, 0.0))
        self.assertEqual(data["unlabelled_flagged"], [{"commit": dropped, "subject": "drop an assertion"}])
        self.assertEqual(data["criterion_4"], "undetermined")
        self.assertIn(f"test-integrity: needs a label (flagged): {dropped[:10]} drop an assertion", res.stdout)
        for content, rate, verdict in ((f"{dropped[:8]}\tnoise\n", 0.5, "not met"),
                                       (f"{dropped[:8]}\tgenuine\tnoise\n", 0.0, "met"),
                                       (json.dumps({dropped: {"label": "genuine"}}), 0.0, "met")):
            labels = self.repo / "labels.txt"
            labels.write_text(content, encoding="utf-8")
            res = self.run_integrity("sample", str(out), "--count", "5", "--rev", "HEAD", "--labels", str(labels))
            self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
            data = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual((data["noise_rate"], data["criterion_4"], data["unlabelled_flagged"]), (rate, verdict, []))
        labels.write_text("abc\tmaybe\n", encoding="utf-8")
        res = self.run_integrity("sample", str(out), "--labels", str(labels))
        self.assertEqual(res.returncode, 2, res.stdout + res.stderr)
        self.assertIn("cannot read the labels", res.stderr)


class TestIntegritySetup(unittest.TestCase):
    SUPPORTED = {"version": (3, 12, 1, "final", 0), "impl": "cpython", "gil_disabled": None,
                 "platform": "darwin", "machine": "arm64", "libc": ("", "")}

    def setUp(self):
        self.setup = runpy.run_path(str(SCRIPT))["setup"]
        self.real_run = subprocess.run
        self._dir = tempfile.TemporaryDirectory(prefix="ls-ti-setup-")
        self.addCleanup(self._dir.cleanup)
        self.parent = Path(self._dir.name)
        self.venv = self.parent / "venv"

    def fresh_parent(self):
        for entry in self.parent.iterdir():
            shutil.rmtree(entry) if entry.is_dir() and not entry.is_symlink() else entry.unlink()

    def working_venv(self):
        self.venv.mkdir()
        (self.venv / "sentinel.txt").write_bytes(b"working venv\n")

    def assert_venv_untouched(self):
        self.assertEqual(sorted(p.name for p in self.parent.iterdir()), ["venv"])
        self.assertEqual(sorted(p.name for p in self.venv.iterdir()), ["sentinel.txt"])
        self.assertEqual((self.venv / "sentinel.txt").read_bytes(), b"working venv\n")

    def stub(self, fail=None):
        def run(cmd, *args, **kwargs):
            if "venv" in cmd:
                return self.real_run(cmd, *args, **kwargs)
            step = "pip" if "pip" in cmd else "import" if "-c" in cmd else None
            if step is None:
                raise RuntimeError(f"setup reached {cmd}")
            if step == fail:
                raise subprocess.CalledProcessError(1, cmd)
            return subprocess.CompletedProcess(cmd, 0)
        return run

    def run_setup(self, run, **changes):
        seams = {**self.SUPPORTED, **changes}
        real_config = sysconfig.get_config_var
        implementation = types.SimpleNamespace(**{**vars(sys.implementation), "name": seams["impl"]})
        err = io.StringIO()
        with mock.patch.dict(os.environ, {"LANGSPAN_TEST_INTEGRITY_VENV": str(self.venv)}), \
                mock.patch.object(sys, "version_info", seams["version"]), \
                mock.patch.object(sys, "implementation", implementation), \
                mock.patch.object(sys, "platform", seams["platform"]), \
                mock.patch.object(platform, "machine", return_value=seams["machine"]), \
                mock.patch.object(platform, "libc_ver", return_value=seams["libc"]), \
                mock.patch.object(sysconfig, "get_config_var",
                                  side_effect=lambda name: seams["gil_disabled"] if name == "Py_GIL_DISABLED"
                                  else real_config(name)), \
                mock.patch.object(subprocess, "run", side_effect=run), \
                contextlib.redirect_stderr(err):
            try:
                return self.setup(), err.getvalue()
            except Exception as exc:
                return exc, err.getvalue()

    def test_setup_refuses_an_interpreter_without_a_pinned_wheel_before_touching_the_venv(self):
        cases = {
            "python 3.9": ({"version": (3, 9, 6, "final", 0)}, "Python 3.9"),
            "python 3.10": ({"version": (3, 10, 14, "final", 0)}, "Python 3.10"),
            "python 3.16": ({"version": (3, 16, 0, "final", 0)}, "Python 3.16"),
            "pypy": ({"impl": "pypy"}, "pypy"),
            "free-threaded": ({"version": (3, 13, 1, "final", 0), "gil_disabled": 1}, "free-threaded"),
            "linux aarch64": ({"platform": "linux", "machine": "aarch64", "libc": ("glibc", "2.39")}, "aarch64"),
            "linux musl": ({"platform": "linux", "machine": "x86_64", "libc": ("", "")}, "glibc"),
        }
        for label, (changes, needle) in cases.items():
            with self.subTest(label):
                self.fresh_parent()
                self.working_venv()
                code, err = self.run_setup(self.stub(), **changes)
                self.assert_venv_untouched()
                self.assertEqual(code, 2, err)
                self.assertIn(needle, err)
                self.assertIn("3.11", err)

    def test_a_failed_install_leaves_the_working_venv_and_no_staging_dir(self):
        for fail in ("pip", "import"):
            with self.subTest(fail):
                self.fresh_parent()
                self.working_venv()
                code, err = self.run_setup(self.stub(fail=fail))
                self.assert_venv_untouched()
                self.assertEqual(code, 1, err)
                self.assertIn("existing venv kept", err)

    def failing_rename(self, rollback_fails):
        real_rename = os.rename

        def rename(src, dst):
            if os.fspath(dst) == str(self.venv) and (rollback_fails or os.path.basename(src) == "new"):
                raise OSError(f"rename refused: {src}")
            return real_rename(src, dst)
        return rename

    def test_a_failed_swap_puts_the_old_venv_back(self):
        self.working_venv()
        with mock.patch.object(os, "rename", side_effect=self.failing_rename(rollback_fails=False)):
            code, err = self.run_setup(self.stub())
        self.assert_venv_untouched()
        self.assertEqual(code, 1, err)
        self.assertIn("existing venv kept", err)

    def test_a_failed_rollback_keeps_the_old_venv_and_names_it(self):
        self.working_venv()
        with mock.patch.object(os, "rename", side_effect=self.failing_rename(rollback_fails=True)):
            code, err = self.run_setup(self.stub())
        self.assertEqual(code, 1, err)
        self.assertNotIn("existing venv kept", err)
        self.assertFalse(self.venv.exists())
        [scratch] = list(self.parent.iterdir())
        self.assertEqual(sorted(p.name for p in scratch.iterdir()), ["old"])
        self.assertEqual(sorted(p.name for p in (scratch / "old").iterdir()), ["sentinel.txt"])
        self.assertEqual((scratch / "old" / "sentinel.txt").read_bytes(), b"working venv\n")
        self.assertIn(str(scratch / "old"), err)

    def test_setup_removes_only_stale_staging_dirs_without_a_moved_aside_venv(self):
        stale, live, stranded = (self.parent / f".venv-setup-{n}" for n in ("stale", "live", "stranded"))
        for path in (stale / "new", live / "new", stranded / "old"):
            path.mkdir(parents=True)
            (path / "sentinel.txt").write_bytes(b"x\n")
        two_hours_ago = time.time() - 7200
        for path in (stale, stranded):
            os.utime(path, (two_hours_ago, two_hours_ago))
        code, err = self.run_setup(self.stub())
        self.assertEqual(code, 0, err)
        self.assertEqual(sorted(p.name for p in self.parent.iterdir()),
                         [".venv-setup-live", ".venv-setup-stranded", "venv"])
        self.assertTrue((live / "new" / "sentinel.txt").is_file())
        self.assertTrue((stranded / "old" / "sentinel.txt").is_file())
        self.assertIn(str(stranded), err)

    def test_a_successful_install_replaces_or_creates_the_venv(self):
        for existing in (True, False):
            with self.subTest(existing=existing):
                self.fresh_parent()
                if existing:
                    self.working_venv()
                code, err = self.run_setup(self.stub(), platform="linux", machine="x86_64", libc=("glibc", "2.39"))
                self.assertEqual(code, 0, err)
                self.assertEqual(sorted(p.name for p in self.parent.iterdir()), ["venv"])
                self.assertTrue((self.venv / "pyvenv.cfg").is_file())
                self.assertFalse((self.venv / "sentinel.txt").exists())

if __name__ == "__main__":
    unittest.main()
