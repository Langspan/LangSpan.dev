"""Reproduce the trusted historical controls. Run candidate code in the separate pilot sandbox."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
STATUS = {"before":"fb4a60acf50c0154866423464b3ca9d5efc98d7f",
          "after":"a7e21f69ddf8a84b415bb3cae7c9b95ac3932daa"}
POLICY = {"before":"d81865ed0680fdd897cfd46792a4ed5d3f0d681c",
          "after":"7a20fbf24f9c1cc86ab59cd8cc5d479a69ae4dbe"}
RELEASES = {
    "terminal": {"before":("v0.47.1","e012d1b88d618e9c36e7690550f6a4fe7a50ae9f36f27aa22a9fc60d26021683"),
                 "after":("v0.47.2","a386e2dc27260ece66c9b6cfdacbabf838fd855c5c700729ab39ac7739009e7f")},
    "delivery": {"before":("v0.31.5","3a8c7b0585b641e729418facf6dbc12f7b812f48b57ae1255e3672e811f47400"),
                 "after":("v0.40.0","7ae0b389ae99493fb17069a8442b54e336a3136891e21b6fc1e4e229eb4c79a6")}}


def control(program, *args):
    p = subprocess.run([sys.executable, "-IB", HERE / (program + ".py"), *args], capture_output=True,
                       text=True, timeout=240)
    if p.returncode not in (0, 1) or not p.stdout:
        raise RuntimeError(f"{program} produced no observation (exit {p.returncode})")
    return json.loads(p.stdout)


def build_status(ref, scratch):
    archive=scratch / "source.tar"
    with archive.open("wb") as file:
        subprocess.run(["git", "-C", ROOT, "archive", ref, "Cargo.toml", "Cargo.lock", "src", "crates"],
                       stdout=file, check=True)
    with tarfile.open(archive) as source:
        source.extractall(scratch, filter="data")
    examples=scratch/"crates/langspan-core/examples"
    examples.mkdir(exist_ok=True)
    shutil.copyfile(HERE/"status_driver.rs",examples/"history_status.rs")
    target=scratch/"target"
    subprocess.run(["cargo","build","--offline","--locked","-j","2","-p","langspan-core",
                    "--example","history_status"],cwd=scratch,check=True,timeout=240,
                   env={**os.environ,"CARGO_TARGET_DIR":str(target),"CARGO_INCREMENTAL":"0","CARGO_PROFILE_DEV_DEBUG":"0"})
    return target/"debug/examples/history_status"


def release_binary(tag, checksum, scratch):
    name=f"langspan-{tag}-aarch64-apple-darwin.tar.gz"
    subprocess.run(["gh","release","download",tag,"-R","Langspan/LangSpan.dev","--pattern",name,
                    "--dir",scratch],check=True,timeout=90)
    with (scratch/name).open("rb") as archive:
        if hashlib.file_digest(archive,"sha256").hexdigest() != checksum:
            raise ValueError("release checksum mismatch")
    with tarfile.open(scratch/name) as archive:
        exe,=[member for member in archive if member.isfile() and Path(member.name).name=="langspan"]
        binary=scratch/"langspan"
        with archive.extractfile(exe) as file, binary.open("wb") as out:
            shutil.copyfileobj(file,out)
    binary.chmod(0o700)
    return binary


def expected_observation(family, revision, result):
    if family == "terminal":
        by_key = {r["stimulus"]:r for r in result}
        if not by_key["quit"]["passed"]:
            return False
        hangup = by_key["hangup"]
        if revision == "after":
            return hangup["passed"]
        return hangup.get("reason") == "exit_deadline" or hangup.get("exit_code") not in (None, 0)
    if revision == "after":
        return result["passed"] is True
    if family == "delivery":
        return (result.get("counts") == [0, 1, 1] and result["retry_received"] is False
                and result["repeat_received"] is False and result["control_received"] is True)
    if family == "concurrency":
        trials = result["trials"]
        return (len(trials) == 3 and all(r.get("acknowledged") == 16 for r in trials)
                and any(r["distinct_retained"] < 16 for r in trials))
    cases = result["cases"]
    return (cases[0]["passed"] and not result["bounded"] and cases[-1]["listed"] == 513
            and not cases[-1]["owners_and_counts_match"])


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("family",choices=("performance","concurrency","terminal","delivery"))
    parser.add_argument("revision",choices=("before","after"))
    args=parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        scratch=Path(folder)
        if args.family=="performance":
            result=control("status_probe",build_status(STATUS[args.revision],scratch))
        elif args.family=="concurrency":
            result=control("concurrency_control",POLICY[args.revision])
        else:
            tag,checksum=RELEASES[args.family][args.revision]
            result=control(args.family+"_probe",release_binary(tag,checksum,scratch))
    print(json.dumps(result,sort_keys=True))
    raise SystemExit(0 if expected_observation(args.family, args.revision, result) else 1)
