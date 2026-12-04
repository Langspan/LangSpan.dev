"""Check exact request shapes and event-bound response semantics in the compatibility adapter."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parent))
from accept_v2 import allowed,exact_response


class QueryControls(unittest.TestCase):
    def test_only_the_controller_selected_read_is_allowed(self):
        cmd={"op":"lease","lease_id":"selected"}
        valid={"version":3,"request_id":"read","command":cmd}
        self.assertTrue(allowed(valid,"selected"))
        for change in [{"command":dict(cmd,op="complete")},{"command":dict(cmd,lease_id="other")},
                       {"command":dict(cmd,session_id="extra")},{"request_id":"write"},{"version":3.0},
                       {"extra":True}]:
            self.assertFalse(allowed({**valid,**change},"selected"))

    def test_count_preserving_swaps_and_false_unknowns(self):
        key="selected"
        prior=["owner","completed"]
        data={"lease_id":key,"session_id":"owner","status":"completed"}
        def matches(record):
            return exact_response({"outcome":{"type":"lease_record","lease":record}},key,prior)
        self.assertTrue(matches(data))
        for change in [{"lease_id":"other"},{"session_id":"other"},{"status":"expired"}]:
            self.assertFalse(matches({**data,**change}))
        unknown={"outcome":{"type":"error","code":"unknown_lease"}}
        self.assertTrue(exact_response(unknown,key,None))
        self.assertFalse(exact_response(unknown,key,prior))


if __name__=="__main__":
    unittest.main()
