"""Challenge the external lease-history checker without running a model."""
from pathlib import Path
import sys
import unittest
sys.path.insert(0,str(Path(__file__).resolve().parent))
from accept import ALICE, BOB, history, terminal_matches


class HistoryControls(unittest.TestCase):
    def test_same_total_cannot_hide_a_swapped_owner_or_disposition(self):
        def replay(owner, disposition):
            return history([
                {"type":"lease_granted","lease":{"lease_id":"key","session_id":"claude-code."+owner}},
                {"type":disposition,"lease_id":"key"},
            ])
        self.assertTrue(terminal_matches(replay(ALICE,"lease_completed"),"key",ALICE,"completed"))
        self.assertFalse(terminal_matches(replay(BOB,"lease_completed"),"key",ALICE,"completed"))
        self.assertFalse(terminal_matches(replay(ALICE,"lease_expired"),"key",ALICE,"completed"))

    def test_restart_only_invalidates_granted_active_lease(self):
        grant = {"type":"lease_granted","lease":{"lease_id":"key","session_id":"claude-code."+BOB}}
        self.assertFalse(terminal_matches(history([]),"key",BOB,"invalidated"))
        self.assertFalse(terminal_matches(history([grant]),"key",BOB,"invalidated"))
        boot = {"type":"booted","generation":2}
        self.assertTrue(terminal_matches(history([grant,boot]),"key",BOB,"invalidated"))
        self.assertFalse(terminal_matches(history([boot,grant]),"key",BOB,"invalidated"))


if __name__=="__main__":
    unittest.main()
