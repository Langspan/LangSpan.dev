"""Offline unit controls for native inventory admission."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from codex_qualification import EXPECTED, check_inventory, inventory


class Admission(unittest.TestCase):
    def test_both_native_encodings(self):
        ns={"type":"namespace","name":"example","tools":[{"type":"function","name":"action"}]}
        for request in ({"tools":[ns]}, {"input":[{"type":"additional_tools","tools":[ns]}]}):
            self.assertEqual(inventory(request),["example.action"])

    def test_reject_unexpected_missing_and_duplicate_entries(self):
        check_inventory(sorted(EXPECTED))
        for schema in (EXPECTED|{"collaboration.spawn_agent"},EXPECTED-{"functions.exec"},
                       sorted(EXPECTED)+["functions.exec"]):
            with self.assertRaises(ValueError):
                check_inventory(schema)


if __name__=="__main__":
    unittest.main()
