import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from campaign import Campaign, ESTIMATE, LIMIT


ROLES = ("lead", "worker1", "worker2", "worker3")
PINS = dict(host_version="codex-cli 0.174.0", model="gpt-6.2-sol", effort="medium", service_tier="default",
            binary_sha256="274801d353c2839b85ab1939bb109ab54375e3a8f7a2eac05525f276f0663a4f")
SKILLS = {".codex/AGENTS.md": "0c88df96fc1f00bbc4827f775e5a3df84226905ae75823b700ece3f3636d4664"}


def write_receipts(book, row, amounts, charges, setup=None):
    state = book.status()
    directory = book.path.parent / f"slot-{row['slot']:02d}"
    directory.mkdir(exist_ok=True)
    conditions = dict(PINS, candidate=state["candidate"], harness=state["harness"],
                      skill_hashes=SKILLS if row["arm"] == "B" else {})
    if setup is None:
        setup = dict(conditions=conditions, isolation=dict.fromkeys(
            ("participant_files", "processes", "host_history", "service_state"), True))
    provider = dict(slot=row["slot"], receipt="fixture provider record", members=dict(zip(ROLES, ROLES)),
                    threads=amounts, phases=charges)
    for name, record in (("setup", setup), ("provider", provider)):
        (directory / (name + ".json")).write_text(json.dumps(record))


def finish(book, amount, status="failed"):
    row = book.start()
    amounts = dict.fromkeys(ROLES, 1)
    amounts["lead"] = amount - 3
    book.observe(row["slot"], "first", {k: dict(input=v, cached_input=0, output=0, complete=True)
                                        for k, v in amounts.items()})
    write_receipts(book, row, amounts, dict(first=amount, repair=0, evaluation=0, rescue=0))
    book.close(row["slot"], status, amount, "provider receipt")
    return row["slot"]


class CampaignTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.ledger = Campaign.create(Path(directory.name), "11b90284f5c04d35a8a1e4bd522c0439857e7f8c", "2" * 40)

    def test_requires_full_pair_even_before_second_arm(self):
        finish(self.ledger, LIMIT - 2 * ESTIMATE + 1)
        with self.assertRaisesRegex(ValueError, "pair allowance") as refused:
            self.ledger.start()
        state = self.ledger.status()
        print(f"Budget rehearsal: {state['remaining']} remain, pair estimate {state['pair_estimate']}. {refused.exception}")

    def test_four_terminal_rollouts_settle_the_slot_without_external_billing(self):
        from usage import read_usage
        row = self.ledger.start()
        sessions = self.ledger.path.parent / "slot-01/first-sessions"
        sessions.mkdir(parents=True)
        rollout = Path(__file__).with_name("rollout-usage.jsonl").read_text()
        for role in ROLES:
            (sessions / (role + ".jsonl")).write_text(rollout.replace("fixture-thread", role) +
                json.dumps({"type": "event_msg", "payload": {"type": "task_complete"}}) + "\n")
        receipt = read_usage(sessions.glob("*.jsonl"))
        self.assertTrue(receipt["complete"])
        self.ledger.observe(1, "first", receipt["threads"])
        self.ledger.close(1, "failed", None, "review retained journals")
        write_receipts(self.ledger, row, dict.fromkeys(ROLES, 107898),
                       dict(first=431592, repair=0, evaluation=0, rescue=0))
        index = sessions.parent / "provider.json"
        index.write_text(json.dumps(dict(json.loads(index.read_text()), receipt="first-sessions/*.jsonl")))
        self.ledger.reconcile(1, receipt["total"], "slot-01/first-sessions")
        self.assertIsNone(self.ledger.status()["slots"][0]["usd"])
        self.assertEqual(self.ledger.start()["slot"], 2)

    def test_exact_pair_allowance_lacks_in_flight_margin(self):
        finish(self.ledger, LIMIT - 2 * ESTIMATE)
        with self.assertRaisesRegex(ValueError, "in-flight margin"):
            self.ledger.start()

    def test_one_token_short_of_pair_plus_margin_refuses_second_arm(self):
        finish(self.ledger, LIMIT - 2_888_679)
        with self.assertRaisesRegex(ValueError, "in-flight margin"):
            self.ledger.start()
        self.assertEqual(len(self.ledger.status()["slots"]), 1)

    def test_exact_pair_plus_margin_admits_second_arm(self):
        finish(self.ledger, LIMIT - 2_888_680)
        self.assertEqual(self.ledger.start()["arm"], "B")

    def test_first_observed_pair_sets_both_estimates(self):
        for amount in (3_500_000, 3_500_000):
            finish(self.ledger, amount)
        self.assertEqual(self.ledger.status()["pair_estimate"], 7_000_000)
        with self.assertRaisesRegex(ValueError, "in-flight margin"):
            self.ledger.start()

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
        with self.assertRaisesRegex(ValueError, "usage|receipt"):
            self.ledger.start()

    def test_checkpoint_counts_four_slots_and_continues_without_review(self):
        for _ in range(4):
            finish(self.ledger, 600000)
        summary = self.ledger.status()
        self.assertEqual(summary["checkpoint"], "continue")
        self.assertEqual(summary["remaining"], 17600000)
        self.assertEqual(summary["pair_estimate"], 2 * ESTIMATE)
        self.assertEqual(self.ledger.start()["slot"], 5)

    def test_infeasible_checkpoint_cannot_resume(self):
        for amount in (300000, 300000, 1150000, 1150000):
            finish(self.ledger, amount)
        self.assertEqual(self.ledger.status()["checkpoint"], "stop")
        self.assertEqual(self.ledger.status()["pair_estimate"], 2300000)
        with self.assertRaisesRegex(ValueError, "insufficient allowance"):
            self.ledger.start()

    def test_checkpoint_names_each_broken_receipt_and_refuses_slot_five(self):
        for _ in range(4):
            finish(self.ledger, 600000)
        directory = self.ledger.path.parent / "slot-02"
        for file, section, fields, invalid in [
                ("setup", "conditions", (*PINS, "candidate", "harness", "skill_hashes"), None),
                ("setup", "isolation", ("participant_files", "processes", "host_history", "service_state"), False),
                ("provider", "phases", ("evaluation", "repair", "rescue", "first"), 77),
                ("provider", "members", ("worker3",), "worker1"),
                ("provider", "threads", ("worker2",), 123)]:
            path = directory / (file + ".json")
            original = path.read_text()
            for field in fields:
                with self.subTest(field=field):
                    changed = json.loads(original)
                    changed[section][field] = invalid
                    path.write_text(json.dumps(changed))
                    reason = field if section not in ("threads", "members") else "usage"
                    self.assertEqual(self.ledger.status()["checkpoint"], "stop")
                    with self.assertRaisesRegex(ValueError, reason):
                        self.ledger.start()
                    self.assertEqual(len(self.ledger.status()["slots"]), 4)
                    path.write_text(original)

    def test_extra_repair_thread_is_charged_and_stops_admission(self):
        row = self.ledger.start()
        meter = dict(input=10, cached_input=0, output=0, complete=True)
        self.ledger.observe(1, "first", dict.fromkeys(ROLES, meter))
        self.ledger.observe(1, "repair", {"fifth": meter})
        write_receipts(self.ledger, row, dict.fromkeys((*ROLES, "fifth"), 10),
                       dict(first=40, repair=10, evaluation=0, rescue=0))
        self.ledger.close(1, "failed", 50, "fixture")
        self.assertEqual(self.ledger.status()["spent"], 50)
        with self.assertRaisesRegex(ValueError, "repair.*lead"):
            self.ledger.start()

    def test_all_24_slots_count_and_no_extra_pair_starts(self):
        for _ in range(24):
            finish(self.ledger, 600000)
        self.assertEqual(self.ledger.status()["projected"], 0)
        with self.assertRaisesRegex(ValueError, "all 24 slots consumed"):
            self.ledger.start()

    def test_missing_and_invalid_receipt_blocks_admission(self):
        finish(self.ledger, 100)
        path = self.ledger.path.parent / "slot-01/provider.json"
        for invalid in (None, "{", "[]"):
            if invalid is None:
                path.unlink()
            else:
                path.write_text(invalid)
            with self.assertRaisesRegex(ValueError, "missing slot usage receipt"):
                self.ledger.start()

    def test_recorded_stop_blocks_admission(self):
        self.ledger.stop("provider cap withdrawn")
        with self.assertRaisesRegex(ValueError, "provider cap withdrawn"):
            self.ledger.start()

    def test_cannot_reinitialize_campaign(self):
        with self.assertRaises(FileExistsError):
            Campaign.create(self.ledger.path.parent, "11b90284f5c04d35a8a1e4bd522c0439857e7f8c", "4" * 40)
        self.assertEqual(self.ledger.status()["slots"], [])
