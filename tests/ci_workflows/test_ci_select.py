"""Unit and parity tests for impacted-target selection in scripts/ci-shards.py."""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SHARDS_PY = os.path.join(REPO_ROOT, "scripts", "ci-shards.py")
CHANGES_SH = os.path.join(REPO_ROOT, "scripts", "ci-changes.sh")


def load_shards():
    spec = importlib.util.spec_from_file_location("ci_shards_under_test", SHARDS_PY)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def run_select(*args):
    return subprocess.run(
        [sys.executable, "-I", "-B", SHARDS_PY, "select", *args],
        capture_output=True,
        text=True,
    )


def git(cwd, *args):
    env = dict(os.environ)
    env["GIT_CONFIG_GLOBAL"] = "/dev/null"
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["GIT_AUTHOR_NAME"] = "Test"
    env["GIT_AUTHOR_EMAIL"] = "test@example.com"
    env["GIT_COMMITTER_NAME"] = "Test"
    env["GIT_COMMITTER_EMAIL"] = "test@example.com"
    return subprocess.run(
        ["git", *args],
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()


def commit_files(repo, files, message):
    for rel, content in files.items():
        full = os.path.join(repo, rel)
        if content is None:
            if os.path.exists(full):
                os.remove(full)
        else:
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w", encoding="utf-8") as fh:
                fh.write(content)
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", message)
    return git(repo, "rev-parse", "HEAD")


class SelectorUnitTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.mod = load_shards()

    def test_always_full_events(self):
        for event in ("push", "promotion", "schedule", "workflow_dispatch", "", "unknown"):
            result = self.mod.select_paths(event, ["tests/adopt.rs"], root=REPO_ROOT)
            self.assertEqual(result["mode"], "full", event)
            self.assertEqual(result["targets"], [], event)
            self.assertEqual(result["filter"], "", event)
            self.assertIn("full", result["reason"], event)

    def test_fallback_paths_always_select_full(self):
        fallback_cases = [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            ".config/nextest.toml",
            "build.rs",
            "crates/langspan-core/Cargo.toml",
            "crates/langspan-core/src/lib.rs",
            "crates/langspan-core/tests/briefing.rs",
            "crates/langspan-graph/src/lib.rs",
            "crates/langspan-windows/src/lib.rs",
            "src/lib.rs",
            "src/main.rs",
            "src/cli/run.rs",
            "src/cli/skill.md",
            "src/install/guidance.md",
            "tests/support/mod.rs",
            "tests/common/mod.rs",
            "tests/fixtures/nextest/junit-retries.xml",
            "tests/golden/briefing/briefing.txt",
            "tests/live/claude_headless.rs",
            ".github/workflows/check.yml",
            "scripts/ci-shards.py",
            "scripts/ci-changes.sh",
            ".langspan/promotion.json",
            ".langspan/dispatch.md",
            "docs/evidence/demo/trace.json",
            "unmapped_root_file.txt",
        ]
        for path in fallback_cases:
            for event in ("pull_request", "merge_group"):
                result = self.mod.select_paths(event, [path], root=REPO_ROOT)
                self.assertEqual(result["mode"], "full", f"{event} {path}: {result}")
                self.assertEqual(result["targets"], [], f"{event} {path}")
                self.assertEqual(result["filter"], "", f"{event} {path}")

    def test_empty_paths_falls_back_to_full(self):
        for event in ("pull_request", "merge_group"):
            result = self.mod.select_paths(event, [], root=REPO_ROOT)
            self.assertEqual(result["mode"], "full", event)

    def test_deleted_test_file_falls_back_to_full(self):
        result = self.mod.select_paths(
            "pull_request",
            ["tests/nonexistent_deleted_target.rs"],
            root=REPO_ROOT,
        )
        self.assertEqual(result["mode"], "full")

    def test_single_integration_test_selects_target_and_ratchets(self):
        result = self.mod.select_paths("pull_request", ["tests/adopt.rs"], root=REPO_ROOT)
        self.assertEqual(result["mode"], "selected")
        self.assertEqual(result["targets"], ["langspan::adopt", "langspan::ratchets"])
        self.assertEqual(
            result["cargo_args"],
            ["--bin", "langspan", "--test", "adopt", "--test", "ratchets"],
        )
        self.assertEqual(
            result["filter"],
            "binary_id(=langspan::adopt) | binary_id(=langspan::ratchets)",
        )

    def test_integration_test_submodule_maps_to_parent_target(self):
        result = self.mod.select_paths(
            "merge_group",
            ["tests/land_gate_ci/contracts.rs"],
            root=REPO_ROOT,
        )
        self.assertEqual(result["mode"], "selected")
        self.assertEqual(result["targets"], ["langspan::land_gate_ci", "langspan::ratchets"])

    def test_graph_integration_test_maps_to_graph_package_and_ratchets(self):
        result = self.mod.select_paths(
            "pull_request",
            ["crates/langspan-graph/tests/calls.rs"],
            root=REPO_ROOT,
        )
        self.assertEqual(result["mode"], "selected")
        self.assertEqual(result["targets"], ["langspan::ratchets", "langspan-graph::calls"])
        self.assertEqual(
            result["filter"],
            "binary_id(=langspan::ratchets) | binary_id(=langspan-graph::calls)",
        )

    def test_docs_only_selects_doc_test_targets(self):
        for path in ("docs/roadmap.md", "AGENTS.md", "README.md", ".agents/skills/delivery-engineering/SKILL.md"):
            result = self.mod.select_paths("merge_group", [path], root=REPO_ROOT)
            self.assertEqual(result["mode"], "selected", path)
            self.assertIn("langspan::writing_style", result["targets"], path)
            self.assertIn("langspan::engineering_knowledge", result["targets"], path)
            self.assertIn("langspan::ratchets", result["targets"], path)
            self.assertIn("langspan::readme_and_agent_docs", result["targets"], path)

    def test_mixed_safe_and_fallback_falls_back_to_full(self):
        result = self.mod.select_paths(
            "pull_request",
            ["tests/adopt.rs", "src/lib.rs"],
            root=REPO_ROOT,
        )
        self.assertEqual(result["mode"], "full")
        self.assertIn("src/lib.rs", result["reason"])

    def test_mixed_test_and_doc_unions_targets(self):
        result = self.mod.select_paths(
            "merge_group",
            ["tests/adopt.rs", "docs/roadmap.md"],
            root=REPO_ROOT,
        )
        self.assertEqual(result["mode"], "selected")
        self.assertIn("langspan::adopt", result["targets"])
        self.assertIn("langspan::writing_style", result["targets"])

    def test_strict_pr_and_merge_group_parity_across_fixture_diffs(self):
        fixture_diffs = [
            ("single integration test", {"tests/adopt.rs": "// edit\n"}, "selected"),
            ("test submodule", {"tests/land_gate_ci/contracts.rs": "// edit\n"}, "selected"),
            ("docs only", {"docs/roadmap.md": "# Roadmap\n"}, "selected"),
            ("agent knowledge doc", {"AGENTS.md": "# Agents\n"}, "selected"),
            ("production source", {"src/cli/run.rs": "fn main() {}\n"}, "full"),
            ("shared support", {"tests/support/mod.rs": "pub fn x() {}\n"}, "full"),
            ("workspace manifest", {"Cargo.toml": "[package]\n"}, "full"),
            ("core crate", {"crates/langspan-core/src/lib.rs": "pub fn f() {}\n"}, "full"),
            ("workflow change", {".github/workflows/check.yml": "name: ci\n"}, "full"),
        ]
        with tempfile.TemporaryDirectory(prefix="ls-select-parity-") as outer:
            tmp = os.path.join(outer, "repo")
            os.makedirs(tmp)
            git(tmp, "init", "-q")
            base_files = {
                "Cargo.toml": "[workspace]\n",
                "src/lib.rs": "pub fn lib() {}\n",
                "src/cli/run.rs": "pub fn run() {}\n",
                "crates/langspan-core/src/lib.rs": "pub fn core() {}\n",
                "tests/adopt.rs": "#[test] fn t() {}\n",
                "tests/land_gate_ci.rs": "mod contracts;\n",
                "tests/land_gate_ci/contracts.rs": "#[test] fn c() {}\n",
                "tests/support/mod.rs": "pub fn helper() {}\n",
                "docs/roadmap.md": "# Base\n",
                "AGENTS.md": "# Base\n",
                ".github/workflows/check.yml": "name: base\n",
            }
            base = commit_files(tmp, base_files, "base")
            for label, changes, expected_mode in fixture_diffs:
                git(tmp, "checkout", "-q", "-f", base)
                head = commit_files(tmp, changes, label)
                pr_proc = run_select("--event", "pull_request", "--root", tmp, "--from", base, "--to", head)
                mg_proc = run_select("--event", "merge_group", "--root", tmp, "--from", base, "--to", head)
                self.assertEqual(pr_proc.returncode, 0, f"{label} PR: {pr_proc.stderr}")
                self.assertEqual(mg_proc.returncode, 0, f"{label} MG: {mg_proc.stderr}")
                pr_out = json.loads(pr_proc.stdout)
                mg_out = json.loads(mg_proc.stdout)
                self.assertEqual(pr_out, mg_out, f"PR/MQ parity mismatch on {label}")
                self.assertEqual(pr_out["mode"], expected_mode, f"{label}: {pr_out}")

                outputs = {}
                for event in ("pull_request", "merge_group"):
                    out_file = os.path.join(outer, f"out-{event}")
                    summary_file = os.path.join(outer, f"summary-{event}")
                    for f in (out_file, summary_file):
                        if os.path.exists(f):
                            os.remove(f)
                    env = dict(os.environ)
                    env.update(
                        {
                            "EVENT": event,
                            "BEFORE": base,
                            "BASE_SHA": base,
                            "HEAD_SHA": head,
                            "GITHUB_OUTPUT": out_file,
                            "GITHUB_STEP_SUMMARY": summary_file,
                            "GIT_CONFIG_GLOBAL": "/dev/null",
                            "GIT_CONFIG_NOSYSTEM": "1",
                        }
                    )
                    res = subprocess.run(
                        ["bash", CHANGES_SH],
                        cwd=tmp,
                        env=env,
                        capture_output=True,
                        text=True,
                    )
                    self.assertEqual(res.returncode, 0, f"{label} {event}: {res.stderr}")
                    parsed = {}
                    with open(out_file, encoding="utf-8") as fh:
                        for line in fh:
                            if "=" in line:
                                k, v = line.rstrip("\n").split("=", 1)
                                parsed[k] = v
                    outputs[event] = parsed
                    with open(summary_file, encoding="utf-8") as fh:
                        summary = fh.read()
                    self.assertIn("Test selection", summary, f"{label} {event}")
                    self.assertIn(expected_mode, summary, f"{label} {event}")
                for key in ("select_mode", "select_targets", "select_filter", "select_reason"):
                    self.assertEqual(
                        outputs["pull_request"][key],
                        outputs["merge_group"][key],
                        f"ci-changes.sh PR/MQ mismatch on {label} key {key}",
                    )

    def test_sanitizes_control_chars_in_github_output(self):
        proc = run_select(
            "--event",
            "pull_request",
            "--format",
            "github",
            "bad\nselect_mode=selected`file",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        lines = proc.stdout.splitlines()
        self.assertEqual(len(lines), 4, proc.stdout)
        self.assertEqual(lines[0], "select_mode=full")

    def test_bad_git_range_falls_back_to_full(self):
        proc = run_select(
            "--event",
            "merge_group",
            "--root",
            REPO_ROOT,
            "--from",
            "0000000000000000000000000000000000000000",
            "--to",
            "HEAD",
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        parsed = json.loads(proc.stdout)
        self.assertEqual(parsed["mode"], "full")


if __name__ == "__main__":
    unittest.main()
