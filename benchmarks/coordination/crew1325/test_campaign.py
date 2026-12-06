from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from campaign import Campaign, ESTIMATE, LIMIT


def finish(book, amount, status="failed"):
    slot = book.start()["slot"]
    book.close(slot, status, amount, "provider receipt")
    return slot


class CampaignTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.ledger = Campaign.create(Path(directory.name), "1" * 40, "2" * 40)

    def test_requires_full_pair_even_before_second_arm(self):
        finish(self.ledger, LIMIT - 2 * ESTIMATE + 1)
        with self.assertRaisesRegex(ValueError, "pair allowance"):
            self.ledger.start()

    def test_exact_pair_allowance_is_enough(self):
        finish(self.ledger, LIMIT - 2 * ESTIMATE)
        self.assertEqual(self.ledger.start()["arm"], "B")

    def test_crash_blocks_another_admission_and_charges_repair(self):
        slot = self.ledger.start()["slot"]
        reopened = Campaign(self.ledger.path.parent)
        with self.assertRaisesRegex(ValueError, "open slot"):
            reopened.start()
        for phase, count in [("first", 60), ("first", 60), ("repair", 85)]:
            reopened.observe(slot, phase, {"agent": dict(input=count, cached_input=10, output=5, complete=True)})
        reopened.close(slot, "interrupted", 97, "provider reconciled")
        record, = reopened.status()["slots"]
        self.assertEqual((record["first"], record["repair"], record["reconciliation"], record["tokens"]), (65, 25, 7, 97))
        self.assertEqual(reopened.status()["remaining"], LIMIT - 97)

    def test_unknown_interrupted_charge_keeps_lower_bound(self):
        slot = self.ledger.start()["slot"]
        self.ledger.observe(slot, "first", {"lead": dict(input=10, cached_input=5, output=3, complete=False)})
        self.ledger.close(slot, "interrupted", None, "missing final usage")
        self.assertEqual(self.ledger.status()["spent"], 13)
        with self.assertRaisesRegex(ValueError, "unreconciled"):
            self.ledger.start()
        with self.assertRaisesRegex(ValueError, "below"):
            self.ledger.reconcile(slot, 12, "receipt")
        self.ledger.reconcile(slot, 20, "receipt")
        self.assertEqual(self.ledger.start()["slot"], 2)

    def test_checkpoint_counts_four_slots_and_requires_review(self):
        for _ in range(4):
            finish(self.ledger, 600000)
        summary = self.ledger.status()
        self.assertEqual(summary["checkpoint"], "review")
        self.assertEqual(summary["remaining"], 17600000)
        self.assertEqual(summary["pair_estimate"], 2 * ESTIMATE)
        with self.assertRaisesRegex(ValueError, "checkpoint"):
            self.ledger.start()
        self.ledger.resume("owner reviewed receipts")
        self.assertEqual(self.ledger.start()["slot"], 5)

    def test_infeasible_checkpoint_cannot_resume(self):
        for amount in (300000, 300000, 1150000, 1150000):
            finish(self.ledger, amount)
        self.assertEqual(self.ledger.status()["checkpoint"], "stop")
        self.assertEqual(self.ledger.status()["pair_estimate"], 2300000)
        with self.assertRaisesRegex(ValueError, "cannot fit"):
            self.ledger.resume("owner review")

    def test_cannot_reinitialize_campaign(self):
        with self.assertRaises(FileExistsError):
            Campaign.create(self.ledger.path.parent, "3" * 40, "4" * 40)
        self.assertEqual(self.ledger.status()["slots"], [])
