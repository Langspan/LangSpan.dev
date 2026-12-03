"""Compile two unmodified historical modules and run the same contention challenge."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent


def run(ref, build):
    def blob(path):
        return subprocess.check_output(["git", "-C", ROOT, "show", ref + ":" + path])
    src = build / "src"
    src.mkdir(parents=True)
    for name, path in (("local", "src/fs/local.rs"), ("policy", "src/dispatch/worker_commit_policy.rs")):
        (src / (name + ".rs")).write_bytes(blob(path))
    (src / "main.rs").write_bytes((HERE / "concurrency_driver.rs").read_bytes())
    # Copy the historical dependency constraints, including target-specific rustix features.
    manifest = tomllib.loads(blob("Cargo.toml").decode())
    rustix = manifest["dependencies"].get("rustix") or next(
        g["dependencies"]["rustix"] for g in manifest["target"].values() if "rustix" in g.get("dependencies", {}))
    version = lambda dep: dep if isinstance(dep, str) else dep["version"]
    (build / "Cargo.toml").write_text('[package]\nname="historical_policy"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
        + 'serde={version=' + json.dumps(version(manifest["dependencies"]["serde"])) + ',features=["derive"]}\n'
        + 'tokio={version=' + json.dumps(version(manifest["dependencies"]["tokio"])) + ',features=["net"]}\n'
        + 'serde_json=' + json.dumps(version(manifest["dependencies"]["serde_json"])) + '\n'
        + 'rustix={version=' + json.dumps(version(rustix)) + ',features=' + json.dumps(rustix["features"]) + '}\n')
    subprocess.run(["cargo", "build", "--offline", "-q", "-j", "2"], cwd=build, check=True, timeout=180,
                   env={**os.environ, "CARGO_TARGET_DIR":str(build / "target"), "CARGO_INCREMENTAL":"0",
                        "CARGO_PROFILE_DEV_DEBUG":"0", "RUSTFLAGS":"-Awarnings"})
    results = []
    for _ in range(3):
        with tempfile.TemporaryDirectory() as state:
            try:
                out = subprocess.check_output([build / "target/debug/historical_policy", state], timeout=20, text=True)
            except subprocess.TimeoutExpired:
                results.append(dict(attempted=16, passed=None, reason="20_second_deadline"))
                continue
            response = json.loads(out)
            branches = response["branches"]
            expected = {f"refs/heads/worker-{i}" for i in range(16)}
            results.append(dict(attempted=16, acknowledged=response["successful"], distinct_retained=len(set(branches)),
                                passed=response["successful"] == 16 and set(branches) == expected))
    verdict = False if any(r["passed"] is False for r in results) else (
        None if any(r["passed"] is None for r in results) else True)
    return dict(ref=ref, trials=results, passed=verdict)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rev")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as scratch:
        result = run(args.rev, Path(scratch) / "build")
    print(json.dumps(result, sort_keys=True))
    raise SystemExit(0 if result["passed"] else 1)
