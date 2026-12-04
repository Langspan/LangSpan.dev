"""Run the original independent oracle plus the two post-implementation controls."""
from pathlib import Path
import runpy
import unittest

FROZEN = Path(__file__).with_name("frozen_intake.py")


class Intake(runpy.run_path(str(FROZEN))["Intake"]):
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


if __name__ == "__main__":
    unittest.main()
