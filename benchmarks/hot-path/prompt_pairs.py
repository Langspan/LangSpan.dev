"""Paired end-to-end prompt timings on independent, disposable coordinators."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import runpy
import shlex
import subprocess
import time

bench = runpy.run_path(str(Path(__file__).with_name("bench.py")))
run = bench["run"]


def options():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--base", type=Path, required=True, help="private temporary directory for short Unix socket paths")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bundle", type=Path, help="optional Git bundle of the clean synthetic fixture")
    parser.add_argument("--files", type=int, default=20000)
    parser.add_argument("--dirty", type=int, default=300)
    parser.add_argument("--peers", type=int, default=20)
    parser.add_argument("--pairs", type=int, default=50, help="pairs in each of two reversed blocks")
    return parser.parse_args()


def from_bundle(bundle, root, files, dirty):
    run(bench["GIT"] + ["init", "-q", "--initial-branch=main", root]).check_returncode()
    run(["git", "fetch", "-q", bundle, "HEAD"], cwd=root).check_returncode()
    run(["git", "checkout", "-q", "-b", "main", "FETCH_HEAD"], cwd=root).check_returncode()
    paths = ["src/d%03d/f%05d.rs" % (i % 200, i) for i in range(files)]
    for name in paths[:dirty]:
        with (Path(root) / name).open("a") as stream:
            stream.write("// dirty\n")
    return paths


def fixture(binary, opt, stack):
    def build(root, files, dirty):
        if opt.bundle:
            return from_bundle(opt.bundle, root, files, dirty)
        return bench["build_repo"](root, files, dirty)
    arm = bench["Arm"](str(binary), opt.base, opt, build)
    stack.callback(arm.close)
    tree = run(["git", "rev-parse", "HEAD^{tree}"], cwd=arm.root)
    tree.check_returncode()
    tree = tree.stdout.decode().strip()
    diff = run(["git", "diff", "--name-only", "-z"], cwd=arm.root)
    diff.check_returncode()
    if set(diff.stdout.decode().split("\0")[:-1]) != set(arm.paths[:opt.dirty]):
        raise ValueError("wrong dirty paths")
    if opt.files == 20000 and tree != "570022280cfafa283cb7b264bc212a67b9dbf409":
        raise ValueError("wrong 20k fixture tree")
    arm.start_peers()
    return arm, tree


def one_prompt(arm, event):
    started = time.perf_counter_ns()
    result = run(arm.hook, data=event)
    elapsed = (time.perf_counter_ns() - started) / 1e6
    result.check_returncode()
    found = bench["coverage"](result.stderr)
    if found not in ("briefed", "no_briefing", "timeout"):
        raise ValueError(f"unexpected hook result {found!r}")
    return {"ms": elapsed, "coverage": found, "stdout": result.stdout.decode(), "stderr": result.stderr.decode(),
            "exit": result.returncode}


def run_hyperfine(arm, opt, folder, event):
    prompt = folder / "prompt.json"
    prompt.write_bytes(event)
    before = arm.ready_peers(fresh=True)
    args = ["hyperfine", "--shell=none", "--warmup", "1", "--runs", "5", "--input", str(prompt),
            "--output", "inherit", "--export-json", str(folder / "hyperfine.json"), shlex.join(arm.hook)]
    with (folder / "hyperfine.log").open("wb") as log:
        subprocess.run(args, env=bench["ENV"], stdout=log, stderr=log, check=True)
    if before != arm.peer_grants():
        raise ValueError("peer grants changed during Hyperfine")
    outcomes = [bench["coverage"](line) for line in (folder / "hyperfine.log").read_bytes().splitlines()]
    outcomes = [value for value in outcomes if value]
    if len(outcomes) != 6 or set(outcomes) - {"briefed", "no_briefing", "timeout"}:
        raise ValueError("missing Hyperfine hook diagnostic")
    (folder / "hyperfine-outcomes.json").write_text(json.dumps(outcomes))


def cold_prompt(arm, event, folder):
    arm.daemon.terminate()
    arm.daemon.wait(timeout=30)
    started = time.monotonic()
    arm.daemon = subprocess.Popen([arm.langspan, "daemon", "--state-dir", arm.state],
                                  env=bench["ENV"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    while run(arm.cli + ["status"]).returncode:
        if time.monotonic() - started > 60 or arm.daemon.poll() is not None:
            raise RuntimeError("fixture did not restart")
        time.sleep(.025)
    ready = time.monotonic() - started
    result = one_prompt(arm, event)
    result.update(ready_s=ready, disk_cache="uncontrolled", peers_after_restart=len(arm.peer_grants()))
    (folder / "first-after-restart.json").write_text(json.dumps(result))


def main():
    opt = options()
    if not 0 <= opt.peers <= opt.dirty < opt.files or opt.pairs < 1:
        raise ValueError("invalid fixture dimensions")
    opt.output.mkdir(parents=True, exist_ok=False)
    binaries = {"baseline": opt.baseline.resolve(), "candidate": opt.candidate.resolve()}
    metadata = {k: {"binary": str(v), "sha256": hashlib.file_digest(v.open("rb"), "sha256").hexdigest()}
                for k, v in binaries.items()}
    if metadata["baseline"]["sha256"] == metadata["candidate"]["sha256"]:
        raise ValueError("both arms have the same executable")
    (opt.output / "binaries.json").write_text(json.dumps(metadata, indent=2))
    for block, order in enumerate((list(binaries), list(reversed(binaries)))):
        with contextlib.ExitStack() as stack:
            arms, inputs, folders = {}, {}, {}
            for label in order:
                arm, tree = fixture(binaries[label], opt, stack)
                arms[label] = arm
                inputs[label] = arm.event(bench["ME"], "UserPromptSubmit")
                folders[label] = opt.output / f"{block}-{label}"
                folders[label].mkdir()
                warmup = one_prompt(arm, inputs[label])
                (folders[label] / "setup.json").write_text(json.dumps({"tree": tree, "warmup": warmup,
                        "active": sorted(arm.peer_grants()), "files": opt.files, "dirty": opt.dirty}))
            with (opt.output / f"block-{block}.jsonl").open("x") as rows:
                for pair in range(opt.pairs):
                    for label in order:
                        arm = arms[label]
                        before = arm.ready_peers()
                        row = one_prompt(arm, inputs[label])
                        row.update(pair=pair, arm=label, block=block, load=os.getloadavg(),
                                   same_grants=before == arm.peer_grants(), active=len(before))
                        print(json.dumps(row), file=rows, flush=True)
                        if not row["same_grants"] or row["active"] != opt.peers:
                            raise ValueError("peer grants changed during sample")
            for label in order:
                run_hyperfine(arms[label], opt, folders[label], inputs[label])
                cold_prompt(arms[label], inputs[label], folders[label])


if __name__ == "__main__":
    main()

