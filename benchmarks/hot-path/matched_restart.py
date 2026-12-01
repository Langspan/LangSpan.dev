"""Restart the four compatible client/server combinations from one synthetic SQLite image."""
import argparse
from contextlib import ExitStack, closing
import hashlib
import json
import os
from pathlib import Path
import queue
import runpy
import shutil
import sqlite3
import subprocess
import tempfile
import threading
import time
from types import SimpleNamespace

def digest(path):
    with path.open("rb") as src:
        return hashlib.file_digest(src, "sha256").hexdigest()

def readiness(proc, notices):
    try:
        for line in proc.stderr:
            entry = json.loads(line)
            if entry.get("event") == "daemon_ready":
                notices.put((time.monotonic_ns(), entry["generation"]))
    finally:
        notices.put(None)

def measure(server, client, folder, arm, image, event, bench, hook):
    folder.mkdir(mode=0o700)
    db = folder / "state.sqlite3"
    shutil.copyfile(image, db)
    db.chmod(0o600)
    seed_sha = digest(db)
    notices = queue.Queue()
    started = time.monotonic_ns()
    proc = subprocess.Popen([server, "daemon", "--state-dir", folder], env=bench["ENV"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    reader = threading.Thread(target=readiness, args=(proc, notices), daemon=True)
    reader.start()
    try:
        notice = notices.get(timeout=60)
        if notice is None:
            raise RuntimeError("exited before daemon_ready")
        ready, generation = notice
        cli = [client, "--state-dir", str(folder)]
        before_status = time.monotonic_ns()
        status = bench["run"](cli + ["status", "--json"])
        status_ms = (time.monotonic_ns() - before_status) / 1e6
        status.check_returncode()
        if json.loads(status.stdout)["outcome"]["type"] != "status":
            raise RuntimeError("wrong status response")
        trial = SimpleNamespace(hook=[client, "hook", "claude-code", "--state-dir", str(folder),
                                      "--workspace", "bench", "--root", arm.root], cli=cli, peers=arm.peers)
        row = hook(trial, event)
        grants = bench["Arm"].peer_grants(trial)
        if grants:
            raise RuntimeError("an old grant survived")
        row.update(ready_ms=(ready-started)/1e6, status_ms=status_ms, generation=generation,
                   open_grants=len(grants), seed_sha=seed_sha, load=os.getloadavg())
    finally:
        proc.terminate()
        proc.wait(timeout=30)
        reader.join(timeout=2)
        proc.stderr.close()
    row["shutdown_exit"] = proc.returncode
    return row

def main():
    parser = argparse.ArgumentParser()
    for key in ("base", "output", "binaries"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--driver", type=Path, default=Path(__file__).with_name("prompt_pairs.py"))
    parser.add_argument("--bundle", type=Path)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=False)
    api = runpy.run_path(str(args.driver))
    bench = api["bench"]
    tools = json.loads(args.binaries.read_text())
    opt = SimpleNamespace(base=str(args.base), bundle=args.bundle, files=20000, dirty=300, peers=20)
    with tempfile.TemporaryDirectory(dir=args.base, prefix="h") as sandbox, ExitStack() as stack:
        home = Path(sandbox) / "home"
        home.mkdir(mode=0o700)
        bench["ENV"].clear()
        bench["ENV"].update(PATH=os.environ["PATH"], HOME=str(home), TMPDIR=sandbox,
                            LANGSPAN_AUTOSTART="off", GIT_CONFIG_NOSYSTEM="1", LC_ALL="C")
        arm, tree = api["fixture"](tools["baseline"]["binary"], opt, stack)
        event = arm.event(bench["ME"], "UserPromptSubmit")
        for _ in range(8):
            if api["one_prompt"](arm,event)["coverage"] != "timeout":
                break
        else:
            raise RuntimeError("seed prompt timed out eight times")
        if len(arm.ready_peers()) != 20:
            raise RuntimeError("missing seed peer")
        arm.daemon.terminate()
        arm.daemon.wait(timeout=30)
        arm.daemon = None
        image = args.output / "seed.sqlite3"
        with closing(sqlite3.connect(f"file:{arm.state}/state.sqlite3?mode=ro",uri=True)) as original, closing(sqlite3.connect(image)) as dest:
            original.backup(dest)
            counts = dest.execute("SELECT count(*),max(seq) FROM events").fetchone()
        image.chmod(0o400)
        seed_sha = digest(image)
        (args.output/"seed.json").write_text(json.dumps(dict(sha256=seed_sha,tree=tree,events=counts,binaries=tools)))
        cells = [("baseline","baseline"),("candidate","candidate"),("baseline","candidate"),("candidate","baseline")]
        with (args.output/"attempts.jsonl").open("x") as output:
            for block in range(8):
                offset = block % 4
                order = cells[offset:] + cells[:offset]
                if block >= 4:
                    order.reverse()
                for slot,(server,client) in enumerate(order):
                    folder = Path(sandbox)/f"t{block}{slot}"
                    row = measure(tools[server]["binary"],tools[client]["binary"],folder,arm,image,event,bench,api["one_prompt"])
                    if row["seed_sha"] != seed_sha or row["shutdown_exit"] != 0:
                        raise RuntimeError("seed or clean shutdown mismatch")
                    print(json.dumps(dict(row,block=block,slot=slot,server=server,client=client)),file=output,flush=True)
if __name__ == "__main__":
    main()
