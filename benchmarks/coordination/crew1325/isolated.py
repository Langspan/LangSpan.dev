import argparse
import fcntl
import json
import os
from pathlib import Path
import pwd
import shutil
import subprocess
import tarfile
import time

from checkpoint import campaign_freeze

STAGING = Path("/Volumes/Data/claude-remote/lsd/epic-1142-staging")
HELPER = "/Library/Crew1325/participant"
DISPATCH = Path(HELPER).parent / "dispatch"


def protected_paths(book, home, staging):
    return [str(path.resolve(strict=True)) for path in (home, staging, book.path.parent, book.path)]


def dispatch(action, message, output, directory=DISPATCH, run=subprocess.run):
    lock = os.open(directory, os.O_RDONLY)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        request = directory / "request.json"
        with request.open("x") as stream:
            json.dump(message, stream)
        try:
            request.chmod(0o644)
            run(["/usr/bin/sudo", "-n", "-H", "-u", "crew1325", "--", HELPER, action],
                stdout=output, check=True, timeout=120 if action == "probe" else None)
        finally:
            request.unlink()
    finally:
        os.close(lock)


def accept_evidence(book, row, evidence, archive):
    with tarfile.open(archive, "r:") as bundle:
        for member in bundle:
            path = Path(member.name)
            if (not member.isreg() or member.issparse() or member.size > archive.stat().st_size
                    or path.is_absolute() or ".." in path.parts or not path.parts):
                raise ValueError("unsafe path or file type in participant evidence")
            target = evidence / path
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as out, bundle.extractfile(member) as source:
                shutil.copyfileobj(source, out)
    journal = evidence / "observations.jsonl"
    if journal.is_file():
        with journal.open() as stream:
            for line in stream:
                phase, threads = json.loads(line)
                book.observe(row["slot"], phase, threads)
    return json.loads((evidence / "outcome.json").read_text())["status"]


def launch(directory, staging=STAGING, enroll=False, peer=dispatch):
    book, freeze = campaign_freeze(directory)
    owner = Path(pwd.getpwuid(os.getuid()).pw_dir)
    pins = {k: freeze[k] for k in ("candidate", "harness", "binary_sha256")}
    message = dict(freeze=pins, protected=protected_paths(book, owner, staging))
    peer("probe", message, None)
    if not enroll:
        return
    message["start"] = time.monotonic()
    row = book.start()
    status = "interrupted"
    try:
        message["row"] = {k: row[k] for k in ("slot", "arm", "bundle")}
        evidence = directory / f"slot-{row['slot']:02d}"
        evidence.mkdir(mode=0o700)
        archive = directory / f"slot-{row['slot']:02d}.tar"
        with archive.open("xb") as out:
            try:
                peer("slot", message, out)
            finally:
                out.flush()
                if out.tell():
                    status = accept_evidence(book, row, evidence, archive)
        if not archive.stat().st_size:
            raise ValueError("missing participant evidence")
    except BaseException as error:
        book.stop(f"slot {row['slot']}: {type(error).__name__}: {error}")
        raise
    finally:
        book.close(row["slot"], status, None, "reconcile the retained Codex rollouts before the next slot")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Check isolation or admit one slot from the operator account.")
    parser.add_argument("action", choices=("probe", "slot"))
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    if Path(__file__).resolve() != Path(HELPER).parent / "harness/benchmarks/coordination/crew1325/isolated.py":
        parser.error("run the operator from the installed harness under /Library/Crew1325")
    launch(args.directory.resolve(strict=True), enroll=args.action == "slot")
