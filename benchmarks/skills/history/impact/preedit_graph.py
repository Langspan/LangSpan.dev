"""Reproduce the status-change discovery on a private daemon and an isolated source archive."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time


REV = "fb4a60acf50c0154866423464b3ca9d5efc98d7f"
ROOT = Path(__file__).resolve().parents[4]


def run(*args, cwd=None, env=None):
    return subprocess.check_output(args, cwd=cwd, env=env, text=True).strip()


def discover(work, cli):
    def query(*args):
        reply = json.loads(cli(*args, "--json"))
        return reply.get("outcome", reply)

    cli("workspace", "add", "study", str(work), "--request-id", "register")
    for _ in range(160):
        blind = query("graph", "blind-spots", "study", "--limit", "4")
        coverage = blind["coverage"]
        if coverage["scanned"] and coverage["current_files"] == coverage["indexable_files"] > 0:
            break
        time.sleep(.25)
    else:
        raise RuntimeError("source scan incomplete")
    # Seeds are terms from the public change request and the historical status handler.
    # No path of a caller, test, previous agent or later fix enters a graph query.
    graph = {}
    for op, name in (("symbol", "Status"), ("references", "Status"), ("references", "leases")):
        result = query("graph", op, "study", name)
        rows = result["symbols" if op == "symbol" else "references"]
        sites = {}
        for r in rows:
            sites.setdefault(r["path"], []).append(r["line"])
        graph[op+" "+name] = dict(sites=sites, matched=len(rows), truncated=result["truncated"],
                                  resolution=result.get("resolution"))
    # Follow the enclosing helper of an original-ID status lookup at returned sites.
    helpers = set()
    for path, sites in graph["references Status"]["sites"].items():
        lines = (work/path).read_text().splitlines()
        for line in sites:
            if "state.leases[lease_id]" in lines[line-1]:
                for prior in reversed(lines[:line]):
                    function = re.search(r"\bfn (\w+)\(", prior)
                    if function:
                        helpers.add(function[1])
                        break
    callers = {}
    for helper in sorted(helpers):
        result = query("graph", "symbol", "study", helper, "--detail")
        callers[helper] = [{"path": s["path"], "line": s["line"], "callers": s.get("callers")}
                           for s in result["symbols"]]
    matches = {}
    lexical_calls = {h: {} for h in helpers}
    for file in sorted(work.rglob("*.rs")):
        if ".git" in file.parts:
            continue
        source = file.read_text().splitlines()
        for h in helpers:
            sites = [i for i, s in enumerate(source, 1) if re.search(r"\.\s*"+re.escape(h)+r"\s*\(", s)]
            if sites:
                lexical_calls[h][file.relative_to(work).as_posix()] = sites
        lines = [i for i, s in enumerate(source, 1) if re.search(r"\bleases\b", s)]
        if lines:
            matches[file.relative_to(work).as_posix()] = lines

    # Pre-edit receipt availability is independent of recognizing source consumers.
    state = query("status")["state"]
    coordination = {key: len(state[key]) for key in ("sessions", "intents", "leases")}
    before = query("check", "status", "study")["checks"]
    assert not before
    assert "passed" in cli("check", "run", "study", "--name", "freshness-control", "--", "/usr/bin/true")
    def receipt():
        check, = query("check", "status", "study")["checks"]
        return {"applicability": check["applicability"], "result": check["record"]["result"]["type"],
                "recorded_tree": check["record"]["tree_oid"]}
    current = receipt()
    producer = next(p for p in graph["references Status"]["sites"]
                    if "Command::Status => Ok(Decision" in (work/p).read_text())
    with (work/producer).open("a") as out:
        out.write("\n")
    after = receipt()
    assert (current["applicability"], after["applicability"]) == ("current", "stale")
    assert current["recorded_tree"] == after["recorded_tree"]
    return dict(coverage=coverage, blind_spot_totals=blind["blind_spots"]["totals"], graph=graph,
                source_derived_helper_callers=callers, lexical_helper_calls=lexical_calls, lexical_rust_leases=matches, study_coordination=coordination, prior_check_count=len(before),
                synthetic_check_before_edit=current, synthetic_check_after_edit=after)


def main():
    binary = shutil.which("langspan")
    if not binary:
        sys.exit("langspan is required")
    with tempfile.TemporaryDirectory(prefix="ls-i-", dir="/tmp") as temp:
        base = Path(temp).resolve()
        work, state = base/"src", base/"state"
        work.mkdir()
        state.mkdir(mode=0o700)
        archive = base/"source.tar"
        run("git", "archive", "-o", str(archive), REV, cwd=ROOT)
        run("tar", "-xf", str(archive), "-C", str(work))
        env = {**os.environ, "LANGSPAN_AUTOSTART":"off", "LANGSPAN_STATE_DIR":str(state),
               "GIT_CONFIG_GLOBAL":os.devnull, "GIT_CONFIG_NOSYSTEM":"1"}
        run("git", "init", "-q", cwd=work, env=env)
        run("git", "add", "-f", ".", cwd=work, env=env)
        run("git", "-c", "user.name=study", "-c", "user.email=study@localhost", "commit",
            "--no-gpg-sign", "-qm", "isolated archive", cwd=work, env=env)
        argv = [binary, "--state-dir", str(state)]
        daemon = subprocess.Popen([*argv, "daemon"], env=env, cwd=work,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                if (state/"daemon.sock").is_socket():
                    break
                if daemon.poll() is not None:
                    raise RuntimeError("private daemon exited")
                time.sleep(.05)
            results = discover(work, lambda *args: run(*argv, *args, cwd=work, env=env))
        finally:
            daemon.terminate()
            daemon.wait(timeout=10)
        results.update(revision=REV, archive_sha256=hashlib.sha256(archive.read_bytes()).hexdigest(),
                       product=run(binary, "--version"))
        print(json.dumps(results, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
