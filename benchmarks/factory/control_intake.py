"""Check whether the retained intake oracle detects three specific regressions."""
import hashlib
import io
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
TEST = "benchmarks/factory/test_intake.py"
FROZEN_DIGEST = "207dce95707cb5b56a01314420722804e1e3552c9c53c975f454bb139b9dca22"
MUTATIONS = {
    "drop claim and publication evidence": (
        "Match each proposed claim to versioned evidence, prepare affected materials and identify the publication approver.",
        "Write a press release."),
    "lose delivery authority": ("{args.authority} — {NEXT[args.authority]}",
                                "research — Research and recommend. Record the owner decision."),
    "issue creation during intake": ('print(f"# Internal draft', '''__import__("subprocess").run(["gh", "issue", "create"], check=True)
    print(f"# Internal draft'''),
}


def detected(suite, candidate):
    test = runpy.run_path(str(suite))["Intake"]
    test.render.__globals__["COMMAND"] = candidate
    result = unittest.TextTestRunner(stream=io.StringIO()).run(unittest.defaultTestLoader.loadTestsFromTestCase(test))
    return not result.wasSuccessful()


if __name__ == "__main__":
    source = (ROOT / "scripts/factory-intake.py").read_text()
    with tempfile.TemporaryDirectory() as tmp:
        area = Path(tmp)
        old = ROOT / "benchmarks/factory/frozen_intake.py"
        if hashlib.sha256(old.read_bytes()).hexdigest() != FROZEN_DIGEST:
            raise SystemExit("original acceptance oracle differs from the committed baseline")
        for name, (before, after) in MUTATIONS.items():
            if source.count(before) != 1:
                raise SystemExit(f"review the control against the new implementation: {name}")
            candidate = area / "candidate.py"
            candidate.write_text(source.replace(before, after))
            original, final = detected(old, candidate), detected(ROOT / TEST, candidate)
            print(f"{name}: frozen_detected={original}, calibrated_detected={final}")
            if not final:
                raise SystemExit(1)
