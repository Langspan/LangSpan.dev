"""Measure actual CLI replies on fb4a60ac from two fresh private graph indexes."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import statistics
import subprocess
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from preedit_graph import ROOT, REV


def observe(binary, work, state):
    env = {**os.environ, "LANGSPAN_STATE_DIR": str(state), "LANGSPAN_AUTOSTART": "off"}
    def cli(*args):
        return subprocess.check_output([binary, "--state-dir", state, *args, "--json"], cwd=work, env=env)
    state.mkdir(mode=0o700)
    with subprocess.Popen([binary, "--state-dir", state, "daemon"], cwd=work, env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as daemon:
        try:
            for _ in range(100):
                if (state/"daemon.sock").is_socket():
                    break
                time.sleep(.05)
            start = time.monotonic()
            cli("workspace", "add", "study", str(work), "--request-id", "register")
            for _ in range(300):
                coverage = json.loads(cli("graph", "blind-spots", "study"))["outcome"]["coverage"]
                if coverage["scanned"] and coverage["current_files"] == coverage["indexable_files"] > 0:
                    break
                time.sleep(.05)
            else:
                raise RuntimeError("historical index did not become current")
            index_ms = round((time.monotonic()-start)*1000, 1)
            measurements = {}
            for name, options in (("Status", []), ("lease_status", ["--detail"])):
                samples = []
                for _ in range(11):
                    start = time.monotonic_ns()
                    raw = cli("graph", "symbol", "study", name, *options)
                    samples.append(round((time.monotonic_ns()-start)/1e6, 3))
                answer = json.loads(raw)["outcome"]
                measurements[name] = {
                    "reply_bytes": len(raw), "cli_elapsed_ms": samples,
                    "median_cli_ms": statistics.median(samples), "truncated": answer["truncated"],
                    "definitions": [{k: s[k] for k in ("path","line","kind","signature","callers") if k in s}
                                    for s in answer["symbols"]],
                }
        finally:
            daemon.terminate()
    with binary.open("rb") as stream:
        sha = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"binary_sha256": sha,
            "version": subprocess.check_output([binary, "--version"], text=True).strip(),
            "coverage": coverage, "index_ready_ms": index_ms, "queries": measurements}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="i-") as d:
        temp = Path(d)
        work = temp/"source"
        work.mkdir()
        archive = temp/"original.tar"
        subprocess.run(["git","-C",ROOT,"archive","-o",archive,REV],check=True)
        subprocess.run(["tar","-xf",archive,"-C",work],check=True)
        subprocess.run(["git","init","-q",work],check=True)
        result = {k: observe(binary.resolve(), work, temp/k) for k,binary in vars(args).items()}
        old, new = (result[arm]["queries"] for arm in ("baseline", "candidate"))
        assert old["Status"]["definitions"] == []
        assert old["lease_status"]["definitions"][0]["callers"]["count"] == 0
        assert [d["line"] for d in new["Status"]["definitions"]] == [1983, 2365, 2420]
        callers = new["lease_status"]["definitions"][0]["callers"]
        assert callers == {"count": 6, "sites": [f"tests/hook.rs:{i}" for i in (219,280,281,308,325,379)]}
        assert result["baseline"]["coverage"] == result["candidate"]["coverage"]
        result["source"] = REV
        print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
