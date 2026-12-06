import pytest

from campaign import Campaign, ESTIMATE, LIMIT


@pytest.fixture
def ledger(tmp_path):
    return Campaign.create(tmp_path, "1" * 40, "2" * 40)


def finish(book, amount, status="failed"):
    slot = book.start()["slot"]
    book.close(slot, status, amount, "provider receipt")
    return slot


def test_requires_full_pair_even_before_second_arm(ledger):
    finish(ledger, LIMIT - 2 * ESTIMATE + 1)
    with pytest.raises(ValueError, match="pair allowance"):
        ledger.start()


def test_exact_pair_allowance_is_enough(ledger):
    finish(ledger, LIMIT - 2 * ESTIMATE)
    assert ledger.start()["arm"] == "B"


def test_crash_blocks_another_admission_and_charges_repair(ledger):
    slot = ledger.start()["slot"]
    reopened = Campaign(ledger.path.parent)
    with pytest.raises(ValueError, match="open slot"):
        reopened.start()
    for phase, count in [("first", 60), ("first", 60), ("repair", 85)]:
        reopened.observe(slot, phase, {"agent": dict(input=count, cached_input=10, output=5, complete=True)})
    reopened.close(slot, "interrupted", 97, "provider reconciled")
    record, = reopened.status()["slots"]
    assert (record["first"], record["repair"], record["reconciliation"], record["tokens"]) == (65, 25, 7, 97)
    assert reopened.status()["remaining"] == LIMIT - 97


def test_unknown_interrupted_charge_keeps_lower_bound(ledger):
    slot = ledger.start()["slot"]
    ledger.observe(slot, "first", {"lead": dict(input=10, cached_input=5, output=3, complete=False)})
    ledger.close(slot, "interrupted", None, "missing final usage")
    assert ledger.status()["spent"] == 13
    with pytest.raises(ValueError, match="unreconciled"):
        ledger.start()
    with pytest.raises(ValueError, match="below"):
        ledger.reconcile(slot, 12, "receipt")
    ledger.reconcile(slot, 20, "receipt")
    assert ledger.start()["slot"] == 2


def test_checkpoint_counts_four_slots_and_requires_review(ledger):
    for _ in range(4):
        finish(ledger, 600000)
    summary = ledger.status()
    assert summary["checkpoint"] == "review"
    assert summary["remaining"] == 17600000
    assert summary["pair_estimate"] == 2 * ESTIMATE
    with pytest.raises(ValueError, match="checkpoint"):
        ledger.start()
    ledger.resume("owner reviewed receipts")
    assert ledger.start()["slot"] == 5


def test_infeasible_checkpoint_cannot_resume(ledger):
    for amount in (300000, 300000, 1150000, 1150000):
        finish(ledger, amount)
    assert ledger.status()["checkpoint"] == "stop"
    assert ledger.status()["pair_estimate"] == 2300000
    with pytest.raises(ValueError, match="cannot fit"):
        ledger.resume("owner review")


def test_cannot_reinitialize_campaign(ledger):
    with pytest.raises(FileExistsError):
        Campaign.create(ledger.path.parent, "3" * 40, "4" * 40)
    assert ledger.status()["slots"] == []
