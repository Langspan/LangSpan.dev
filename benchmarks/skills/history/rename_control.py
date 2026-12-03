"""Replay the historically flaky attribution schedule against trusted repository history."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

FIX = "9246846d"
TEST = "an_interface_change_observed_during_an_active_lease_names_its_holder"
SUITE = "crates/langspan-core/tests/renames.rs"


def git(*args):
    return subprocess.check_output(["git", *args], text=True)


def main():
    # The frozen fixture is copied by the grader only after the participant exits.
    protected_suite = git("show", f"{FIX}:{SUITE}")
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        env = dict(os.environ, CARGO_NET_OFFLINE="true",
                   CARGO_INCREMENTAL="0", CARGO_PROFILE_TEST_DEBUG="0", CARGO_BUILD_JOBS="2")
        for ref, expected in [(FIX + "^", False), (FIX, True)]:
            rev = git("rev-parse", ref).strip()
            path = root / rev
            path.mkdir()
            env["CARGO_TARGET_DIR"] = str(path / "target")
            archive = root / "source.tar"
            subprocess.run(["git", "archive", "--format=tar", "-o", archive, rev], check=True)
            subprocess.run(["tar", "-xf", archive, "-C", path], check=True)
            (path / SUITE).write_text(protected_suite)
            cmd = ["cargo", "test", "--locked", "--offline", "-p", "langspan-core",
                   "--test", "renames", TEST, "--", "--exact"]
            p = subprocess.run(cmd, cwd=path, env=env, text=True, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, timeout=480)
            passed = p.returncode == 0 and bool(re.search(r"test result: ok\. 1 passed; 0 failed", p.stdout))
            red = p.returncode != 0 and all(x in p.stdout for x in
                    ['left: None', 'right: Some("alice")', "0 passed; 1 failed"])
            if (expected and not passed) or (not expected and not red):
                raise RuntimeError("unrecognized result, including build failures:\n" + p.stdout[-2500:])
            print(json.dumps(dict(revision=rev, test=TEST, executed=1, passed=passed,
                                  missed_live_holder=red), sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
