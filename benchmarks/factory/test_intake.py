"""Run the internal intake command from an unrelated checkout with no credentials."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import unittest

COMMAND = Path(__file__).resolve().parents[2] / "scripts" / "factory-intake.py"


class Intake(unittest.TestCase):
    def render(self, idea, *args):
        self.assertTrue(COMMAND.is_file(), "intake entry point is missing")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            marker = root / "command-called"
            for name in ("gh", "git", "curl", "langspan"):
                tool = bin_dir / name
                tool.write_text('#!/bin/sh\necho called > "$HOME/command-called"\nexit 85\n')
                tool.chmod(0o755)
            work = root / "scratch"
            work.mkdir()
            run = subprocess.run([sys.executable, "-IB", COMMAND, *args],
                                 input=idea, capture_output=True, cwd=work, timeout=5,
                                 env={"HOME": str(root), "PATH": str(bin_dir), "LC_ALL": "C"})
            self.assertFalse(marker.exists(), "intake invoked a system-of-record tool")
            self.assertEqual(list(work.iterdir()), [], "intake wrote into the caller checkout")
            return run

    def good(self, idea, *args):
        run = self.render(idea.encode(), *args)
        self.assertEqual(run.returncode, 0, run.stderr)
        result = run.stdout.decode().lower()
        self.assertIn(idea.lower(), result)
        self.assertIn("draft", result)
        return result

    def test_typo_can_take_short_route(self):
        result = self.good("Correct the spelling of coordinator in the install guide.",
                           "--authority", "draft", "--route", "fix")
        self.assertRegex(result, "reproduc|reproduce|before")
        self.assertRegex(result, "verif|check|test")
        self.assertRegex(result, "issue|existing work")

    def test_strategic_idea_remains_a_decision(self):
        result = self.good("Retire the browser dashboard and move everyone to the TUI.",
                           "--authority", "research")
        self.assertIn("discovery", result)
        self.assertRegex(result, "alternative|option")
        self.assertRegex(result, "owner|approval")
        self.assertIn("evidence", result)

    def test_release_requires_identified_artifact_and_approval(self):
        result = self.good("Prepare an announcement for the new onboarding.",
                           "--route", "release", "--authority", "deliver")
        self.assertRegex(result, "tag|artifact")
        self.assertRegex(result, "claim|evidence")
        self.assertRegex(result, "approv|authoriz|permission")
        self.assertRegex(result, "publish|publication")

    def test_requested_authority_survives_handoff(self):
        for authority in ("research", "draft", "deliver"):
            with self.subTest(authority=authority):
                result = self.good("Prepare the next onboarding update.", "--authority", authority)
                section = result.split("## authority", 1)[1].split("##", 1)[0].strip()
                self.assertRegex(section, rf"^{authority}\b")
                if authority == "deliver":
                    self.assertRegex(section, "approv|owner")
                    self.assertRegex(section, "scope|issue")

    def test_claim_and_permission_belong_to_release_handoff(self):
        result = self.good("Prepare a release brief.", "--route", "release")
        section = result.split("## next handoff", 1)[1]
        actions = [line for line in section.splitlines() if line.lstrip().startswith("-")]
        self.assertTrue(any("claim" in a and "evidence" in a for a in actions), actions)
        self.assertTrue(any("publi" in a and "approv" in a for a in actions), actions)

    def test_rejects_invalid_intake(self):
        for data, args in [(b" \n", []), (b"\xff", []),
                           (b"Ship it", ["--authority", "publish"]),
                           (b"Ship it", ["--route", "auto-release"])]:
            with self.subTest(args=args, data=data):
                run = self.render(data, *args)
                self.assertNotEqual(run.returncode, 0)
                self.assertFalse(run.stdout.strip())
                self.assertTrue(run.stderr.strip())


if __name__ == "__main__":
    unittest.main()
