import argparse
import grp
import json
import os
from pathlib import Path
import pwd
import shutil
import subprocess
import sys
import tarfile
import tempfile

from checkpoint import run_slot, save, verify_host


def user_processes():
    with subprocess.Popen(["/bin/ps", "-A", "-o", "uid=,pid="], stdout=subprocess.PIPE, text=True) as ps:
        try:
            listing, _ = ps.communicate(timeout=10)
        except BaseException:
            ps.kill()
            raise
        if ps.returncode:
            raise ValueError("could not check trial processes")
        return {int(pid) for uid, pid in map(str.split, listing.splitlines())
                if int(uid) == os.getuid() and int(pid) != ps.pid}


def denied(paths):
    for name in paths[:-1]:
        if os.access(name, os.X_OK):
            raise ValueError(f"trial user can traverse {name}")
        try:
            with os.scandir(name):
                pass
        except PermissionError:
            continue
        raise ValueError(f"trial user can list {name}")
    try:
        with open(paths[-1], "rb"):
            pass
    except PermissionError:
        return
    raise ValueError("trial user can open the private ledger")


class Journal:
    def __init__(self, evidence):
        self.path = evidence / "observations.jsonl"

    def observe(self, slot, phase, threads):
        with self.path.open("a") as stream:
            stream.write(json.dumps([phase, threads]) + "\n")


def check(message, binary):
    user = pwd.getpwnam("crew1325")
    groups = {os.getegid(), *os.getgroups(), *os.getgrouplist(user.pw_name, user.pw_gid)}
    if (os.getuid() != user.pw_uid or os.geteuid() != user.pw_uid or not user.pw_uid
            or grp.getgrnam("admin").gr_gid in groups
            or Path.home() != Path(user.pw_dir)):
        raise ValueError("expected the Standard trial account and its own HOME")
    denied(message["protected"])
    signin = (Path.home() / ".codex/auth.json").resolve(strict=True)
    if not signin.is_relative_to(Path.home()) or signin.stat().st_uid != user.pw_uid or not os.access(signin, os.R_OK):
        raise ValueError("expected the trial user's readable Codex sign-in in its own home")
    pins = verify_host(message["freeze"], binary)
    return signin, pins


def send_evidence(evidence, stream):
    with tarfile.open(fileobj=stream, mode="w|") as bundle:
        for path in sorted(evidence.rglob("*")):
            if path.is_symlink() or not (path.is_dir() or path.is_file()):
                raise ValueError("unexpected file type in participant evidence")
            if path.is_file():
                bundle.add(path, arcname=str(path.relative_to(evidence)), recursive=False)


def worker(action, message, binary, native_path):
    signin, pins = check(message, binary)
    if action == "probe":
        print(json.dumps(dict(uid=os.getuid(), home=str(Path.home()), denied=message["protected"],
                              harness=pins[0], binary_sha256=pins[1], codex=pins[2])))
        return
    row = message["row"]
    with os.fdopen(os.dup(1), "wb") as archive:
        os.dup2(2, 1)
        evidence = Path(tempfile.mkdtemp(prefix=f"crew1325-slot-{row['slot']:02d}-"))
        print(f"Participant evidence until transfer: {evidence}", file=sys.stderr, flush=True)
        before = user_processes()
        try:
            run_slot(row, Journal(evidence), evidence, evidence, binary, signin, native_path,
                     message["freeze"], pins, message["start"])
        finally:
            try:
                remaining = user_processes() - before
                if remaining:
                    path = evidence / "setup.json"
                    setup = json.loads(path.read_text())
                    setup["reset"] = False
                    setup.setdefault("isolation", {})["processes"] = False
                    setup["surviving_trial_pids"] = sorted(remaining)
                    save(path, setup)
                    raise ValueError(f"trial processes survived reset: {sorted(remaining)}")
            finally:
                send_evidence(evidence, archive)
                archive.flush()
                shutil.rmtree(evidence)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=("probe", "slot"))
    parser.add_argument("binary", type=Path)
    parser.add_argument("native_path")
    args = parser.parse_args()
    request = Path("/Library/Crew1325/dispatch/request.json")
    worker(args.action, json.loads(request.read_text()), args.binary, args.native_path)
