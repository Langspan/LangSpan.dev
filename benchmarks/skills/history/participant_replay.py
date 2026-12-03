"""Build a public native pilot patch from its historical Git tree and recheck the resulting binary."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tarfile
import tempfile
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE))
import native_grade
import native_sandbox as sandbox
import status_probe
import terminal_probe

BASES = {
    "terminal": "19701ad0cf97fb9ce09e0d6837edee27c7c78e07",
    "performance": "fb4a60acf50c0154866423464b3ca9d5efc98d7f",
}


def scoped_launcher(binary, work, scratch, directory):
    # No original login environment, home, network, observer files or participant tool processes.
    profile = (sandbox.profile(work, scratch) + "(deny process-exec)(allow process-exec (literal "
               + json.dumps(str(binary)) + "))(deny file-write* (subpath " + json.dumps(str(work)) + "))")
    command = ["/usr/bin/env", "-i", "LANG=C", "TERM=xterm-256color", "LANGSPAN_AUTOSTART=off",
               "PATH=/usr/bin:/bin", "HOME=" + str(scratch), "TMPDIR=" + str(scratch),
               "/usr/bin/sandbox-exec", "-p", profile, str(binary)]
    wrapper = directory / "run-graded-candidate"
    wrapper.write_text("#!/bin/sh\nexec " + shlex.join(command) + ' "$@"\n')
    wrapper.chmod(0o700)
    return wrapper


def replay(task, patch_path, expected_sha, temp_parent=None, observations_per_binary=1):
    if sys.platform != "darwin" or not Path("/usr/bin/sandbox-exec").is_file():
        raise RuntimeError("this native pilot requires macOS with sandbox-exec")
    patch = patch_path.read_bytes()
    if not re.fullmatch(r"[0-9a-f]{64}", expected_sha) or hashlib.sha256(patch).hexdigest() != expected_sha:
        raise ValueError("the patch does not match the published SHA-256")
    ref = BASES[task]
    with tempfile.TemporaryDirectory(dir=temp_parent) as folder:
        area = Path(folder).resolve()
        work, scratch = area / "source", area / "scratch"
        work.mkdir()
        sandbox.environment(scratch)
        archive_path = area / "source.tar"
        with archive_path.open("wb") as f:
            subprocess.run(["git", "-C", ROOT, "archive", ref], stdout=f, check=True)
        with tarfile.open(archive_path) as archive:
            archive.extractall(work, filter="data")
        archive_path.unlink()
        # git apply refuses unsafe paths. A fresh archive has no participant-owned target or Git metadata.
        if patch:
            git = ["/usr/bin/git", "-C", work, "apply", "--whitespace=nowarn", "--allow-empty"]
            for flags in (["--check"], []):
                subprocess.run([*git, *flags, "-"], input=patch, check=True, capture_output=True)
        built = time.monotonic()
        result = dict(task=task, original=ref, patch_sha256=expected_sha, build=None, grade=None)
        try:
            binary = native_grade.build(task, work, scratch)
        except subprocess.TimeoutExpired:
            result.update(reason="build_deadline", build_seconds=round(time.monotonic() - built, 2))
            return result
        result.update(build=bool(binary), build_seconds=round(time.monotonic() - built, 2))
        if not binary:
            result["reason"] = "build_failed"
            return result
        wrapper = scoped_launcher(binary, work, scratch, area)
        if task == "terminal":
            previous_tmp = tempfile.tempdir
            attempts = []
            try:
                tempfile.tempdir = str(scratch)
                for _ in range(observations_per_binary):
                    attempts.append([terminal_probe.run(wrapper, action) for action in ("hangup", "quit")])
            finally:
                tempfile.tempdir = previous_tmp
            result["probe_attempts"] = attempts
            # Score only the first attempt. Extra observations expose run-to-run sensitivity.
            observations = attempts[0]
            if all("exit_code" in r for r in observations):
                result["grade"] = all(r["passed"] for r in observations)
        else:
            try:
                observations = status_probe.observe([str(wrapper)])
            except (RuntimeError, ValueError, KeyError, TypeError, OSError, subprocess.TimeoutExpired):
                result["reason"] = "missing_status_observation"
                return result
            result["grade"] = observations["passed"]
        result["observations"] = observations
        return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("task", choices=BASES)
    parser.add_argument("patch", type=Path)
    parser.add_argument("sha256", help="expected digest from the study ledger")
    parser.add_argument("--scratch-parent", type=Path, help="existing directory with space for a fresh build")
    parser.add_argument("--probe-repetitions", type=int, choices=(1,2,3), default=1)
    args = parser.parse_args()
    print(json.dumps(replay(args.task, args.patch, args.sha256, args.scratch_parent, args.probe_repetitions), sort_keys=True))
