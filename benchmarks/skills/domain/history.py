"""Exercise the same delayed wire message against the actual original and fixed cores."""
import json
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]
FIX = "e83ac8129a5ccc137752d5ae887557a536ca09f6"
BASE = "c077eddeab2f4a2b47e89ec0e254522dda85bd15"
TEST = "delayed_checkout_report_preserves_source_times_and_attribution"
FILE = "crates/langspan-core/tests/checkout_runs.rs"


def check(revision):
    frozen = subprocess.check_output(["git", "show", f"{FIX}:{FILE}"], cwd=ROOT, text=True)
    test = frozen[frozen.index(f"#[test]\nfn {TEST}("):].split("\n#[test]", 1)[0]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        archive = root / "source.tar"
        subprocess.run(["git", "archive", "-o", archive, revision], cwd=ROOT, check=True)
        subprocess.run(["tar", "-xf", archive], cwd=root, check=True)
        if revision == BASE:
            with (root / FILE).open("a") as target:
                target.write("\n" + test)
        run = subprocess.run(["cargo", "test", "--locked", "--offline", "-p", "langspan-core",
                              "--test", "checkout_runs", TEST, "--", "--exact"], cwd=root,
                             text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=300)
        passed = f"test {TEST} ... ok" in run.stdout
        failed = f"test {TEST} ... FAILED" in run.stdout
        # A compile error, missing filter match, or unrelated failure is inconclusive.
        expected_failure = failed and "unknown field `finished_clock_ms`" in run.stdout
        qualifies = ((run.returncode == 0 and passed) if revision == FIX
                     else (run.returncode == 101 and expected_failure))
        if not qualifies:
            raise RuntimeError(run.stdout[-6000:])
        return dict(revision=revision, test=TEST, executed=1, exit=run.returncode, passed=passed,
                    observation="source window and attribution preserved" if passed else "wire field rejected")


if __name__ == "__main__":
    for sha in (BASE, FIX):
        print(json.dumps(check(sha), sort_keys=True), flush=True)
