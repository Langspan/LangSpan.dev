"""Reconstruct a patch, compile frozen Rust test sources and check every retained case by name."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import native_sandbox as sandbox
from participant_replay import BASES, ROOT, scoped_launcher

BASE = BASES["performance"]
FIX = subprocess.check_output(["git","-C",ROOT,"rev-parse","a7e21f69^{commit}"],text=True).strip()
SUITES = ("coordination", "liveness")


def replay(revision, patch=b""):
    if revision not in (BASE, FIX):
        raise ValueError("unknown historical control")
    started = time.monotonic()
    result = dict(revision=revision,patch_sha256=hashlib.sha256(patch).hexdigest(),suites={},passed=False)
    with tempfile.TemporaryDirectory(dir="/private/tmp") as temp:
        area = Path(temp)
        source = area/"source"
        source.mkdir()
        scratch = area/"scratch"
        sandbox.environment(scratch)
        tar = area/"source.tar"
        subprocess.run(["git","-C",ROOT,"archive","-o",tar,revision],check=True)
        subprocess.run(["tar","-xf",tar,"-C",source],check=True)
        if patch:
            subprocess.run(["git","-C",source,"apply","--whitespace=nowarn","-"],input=patch,check=True)
        expected = {}
        files = {}
        for suite in SUITES:
            relative = f"crates/langspan-core/tests/{suite}.rs"
            fixed = subprocess.check_output(["git","-C",ROOT,"show",f"{BASE}:{relative}"])
            dest = source/relative
            if dest.is_symlink() or source not in dest.resolve().parents:
                raise ValueError("invalid fixture destination")
            dest.write_bytes(fixed)
            expected[suite] = set(re.findall(rb"#\[test\]\s+fn (\w+)\(",fixed))
            files[suite] = dest
        env = sandbox.shell_env(source,scratch)
        cmd = ["/usr/bin/sandbox-exec","-p",sandbox.profile(source,scratch),"cargo","test","--no-run",
               "--message-format=json","--locked","--offline","-p","langspan-core"]
        for suite in SUITES:
            cmd += ["--test",suite]
        build = subprocess.run(cmd,cwd=source,env=env,capture_output=True,timeout=300)
        result["build_exit"] = build.returncode
        executables = {}
        for line in build.stdout.splitlines():
            msg = json.loads(line)
            target = msg.get("target",{})
            name = target.get("name")
            if msg.get("reason") == "compiler-artifact" and msg.get("executable") and name in files:
                if Path(target["src_path"]) == files[name] and target["kind"] == ["test"]:
                    executables[name] = Path(msg["executable"]).resolve(strict=True)
        for suite, binary in executables.items():
            if source/"target" not in binary.parents:
                raise ValueError("unexpected test executable")
            wrapper = scoped_launcher(binary,source,scratch,area)
            ran = subprocess.run([wrapper,"--test-threads=1"],env=env,cwd=scratch,capture_output=True,timeout=120)
            names = re.findall(rb"^test (\w+) \.\.\. ok$",ran.stdout,re.M)
            result["suites"][suite] = dict(expected=len(expected[suite]),executed_passing=len(names),
                exact_names=len(names)==len(expected[suite]) and set(names)==expected[suite],exit=ran.returncode)
        result["passed"] = (build.returncode == 0 and set(executables)==set(SUITES)
                            and all(s["expected"] and s["exact_names"] and s["exit"]==0
                                    for s in result["suites"].values()))
    result["seconds"] = round(time.monotonic()-started,2)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("revision",choices=("original","fixed"))
    p.add_argument("--patch",type=Path)
    p.add_argument("--sha256")
    a = p.parse_args()
    patch = a.patch.read_bytes() if a.patch else b""
    if a.patch and hashlib.sha256(patch).hexdigest()!=a.sha256:
        p.error("patch digest mismatch")
    result = replay(BASE if a.revision=="original" else FIX,patch)
    print(json.dumps(result,sort_keys=True))
    raise SystemExit(0 if result["passed"] else 1)
