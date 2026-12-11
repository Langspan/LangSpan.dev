import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


RUN_STATIC_LANES = """
from concurrent.futures import ThreadPoolExecutor
import runpy, subprocess, sys
gate = runpy.run_path(sys.argv[1])
try:
    static, _cargo, *rest = gate["plan"](gate["changed_paths"]())
    lanes = [static] + [lane for lane in rest if all(step[1][0] not in ("cargo", "node") for step in lane)]
    with ThreadPoolExecutor(max_workers=len(lanes)) as workers:
        list(workers.map(gate["run_lane"], lanes))
except (OSError, ValueError, subprocess.CalledProcessError) as error:
    sys.exit(f"land-precheck: {error}")
"""


def git(*args, cwd=None):
    return subprocess.check_output(["git", *args], cwd=cwd, text=True, timeout=30).strip()


def commit(ref):
    return git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}")


def land_target():
    config = Path(git("rev-parse", "--show-toplevel")) / ".langspan" / "land.json"
    data = json.loads(config.read_text(encoding="utf-8")) if config.is_file() else {}
    return f"{data.get('remote', 'origin')}/{data.get('onto', 'main')}"


def precheck(base, tip, scratch):
    root = git("rev-parse", "--show-toplevel")
    for name in git("rev-parse", "--local-env-vars").splitlines():
        os.environ.pop(name, None)
    candidate = scratch / "candidate"
    policy = scratch / "policy"
    for checkout in (candidate, policy):
        git("clone", "-q", "--local", "--shared", "--no-checkout", "--", root, checkout)
    tree = git("-c", "merge.renames=true", "-c", "merge.conflictStyle=merge",
               "-c", "merge.renameLimit=1000", "-c", "diff.renameLimit=1000",
               "merge-tree", "--write-tree", base, tip, cwd=candidate)
    merged = git("-c", "user.name=Precheck", "-c", "user.email=precheck@localhost",
                 "commit-tree", tree, "-p", base, "-m", "Prospective landing", cwd=candidate)
    git("checkout", "-q", "--detach", merged, cwd=candidate)
    git("checkout", "-q", "--detach", base, cwd=policy)
    print(f"land-precheck: base {base}, candidate tree {tree}", flush=True)
    return subprocess.run(
        [sys.executable, "-I", "-B", "-c", RUN_STATIC_LANES, policy / "scripts/land-tier1.py"],
        cwd=candidate, env={**os.environ, "LANGSPAN_GATE_BASE": base, "LANGSPAN_GATE_TIP": tip,
             "LANGSPAN_GATE_POLICY": str(policy)},
        start_new_session=True, timeout=65,
    ).returncode


def main():
    parser = argparse.ArgumentParser(description="Check a prospective landing with the base's Tier 1 static checks.")
    parser.add_argument("tip", nargs="?", default="HEAD")
    parser.add_argument("--base")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="land-precheck-") as directory:
        return precheck(commit(args.base or land_target()), commit(args.tip), Path(directory).resolve())


if __name__ == "__main__":
    try:
        sys.exit(main())
    except subprocess.CalledProcessError as error:
        if error.output:
            print(error.output, file=sys.stderr)
        sys.exit(f"land-precheck: {error}")
    except (OSError, subprocess.TimeoutExpired) as error:
        sys.exit(f"land-precheck: {error}")
