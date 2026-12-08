#!/usr/bin/env python3
"""Hot-path latency benchmark (issue #762).

Times the paths every agent pays on every turn, against a real coordinator
and a real Git repository that this script builds and removes:

- process_floor: `langspan --version`, the cost of starting the process;
- prompt: a Claude Code UserPromptSubmit, the briefing every turn starts with;
- read: a completed Read (PostToolUse), which records the version read;
- write_check: a PreToolUse Write on a clean file, the admission check, while
  peer sessions hold edits on other files;
- write_done: the PostToolUse Write that completes that admission;
- status: `langspan status`;
- status_mine: `langspan status --mine` for one session in the busy checkout.

Each sample is one real child process, timed from spawn to exit, so every
number includes process start. Each hook reply's coverage is checked, so a
path that stops reaching the coordinator fails instead of looking fast; a
hook past its budget is counted as a timeout and its time kept.

Give --langspan more than once to compare builds: each gets its own
repository and coordinator, and their samples alternate, so every build
runs under the same machine load. --rows prints every sample as a JSON line
on stderr.

Run: python3 -I -B benchmarks/hot-path/bench.py --langspan target/release/langspan --base DIR
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time

GIT = ["git", "-c", "user.name=Bench", "-c", "user.email=bench@example.invalid"]
PATHS = ("process_floor", "prompt", "read", "write_check", "write_done", "status", "status_mine")
ENV = dict(os.environ, LANGSPAN_AUTOSTART="off")
ME = "bench-session"


def run(args, cwd=None, data=None):
    return subprocess.run(args, cwd=cwd, input=data, env=ENV, capture_output=True, check=False)


def build_repo(root, files, dirty):
    os.makedirs(root)
    run(GIT + ["init", "-q", "--initial-branch=main", root]).check_returncode()
    paths = ["src/d%03d/f%05d.rs" % (i % 200, i) for i in range(files)]
    for i, path in enumerate(paths):
        os.makedirs(os.path.dirname(os.path.join(root, path)), exist_ok=True)
        with open(os.path.join(root, path), "w") as out:
            out.write("pub fn f%d() -> u32 {\n    %d\n}\n" % (i, i))
    run(GIT + ["add", "."], cwd=root).check_returncode()
    run(GIT + ["commit", "-q", "-m", "init"], cwd=root).check_returncode()
    for path in paths[:dirty]:
        with open(os.path.join(root, path), "a") as out:
            out.write("// dirty\n")
    return paths


def percentile(values, fraction):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, int(round(fraction * (len(ordered) - 1)))))]


def summary(samples):
    return {
        "n": len(samples),
        "p50_ms": round(percentile(samples, 0.50), 2),
        "p99_ms": round(percentile(samples, 0.99), 2),
        "mean_ms": round(sum(samples) / len(samples), 2),
    }


def coverage(stderr):
    for line in reversed(stderr.decode(errors="replace").splitlines()):
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if record.get("event") == "langspan_hook":
            return record.get("coverage", "")
    return ""


class Arm:
    """One build under test: its repository, state directory and coordinator."""

    def __init__(self, langspan, base, options, repo_builder=build_repo):
        self.langspan = os.path.abspath(langspan)
        self.base = tempfile.mkdtemp(prefix="hp", dir=base)
        self.root = os.path.join(self.base, "r")
        self.state = os.path.join(self.base, "s")
        self.daemon = None
        # Let `langspan daemon` create `self.state` owner-only (mode 0700 on
        # Unix, protected owner-only ACL on Windows); `os.makedirs(..., 0o700)`
        # ignores `mode` on Windows and leaves inherited entries that fail the
        # owner-only check.
        self.paths = repo_builder(self.root, options.files, options.dirty)
        self.clean = self.paths[options.dirty:]
        self.daemon = subprocess.Popen(
            [self.langspan, "daemon", "--state-dir", self.state],
            env=ENV,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        self.cli = [self.langspan, "--state-dir", self.state]
        for _ in range(200):
            if run(self.cli + ["status"]).returncode == 0:
                break
            time.sleep(0.05)
        else:
            self.close()
            raise RuntimeError("fixture coordinator did not become ready")
        self.hook = [self.langspan, "hook", "claude-code", "--state-dir", self.state]
        self.hook += ["--workspace", "bench", "--root", self.root]
        self.results = {name: [] for name in PATHS}
        self.timeouts = {name: 0 for name in PATHS}
        self.last_coverage = {}
        self.peers = {"claude-code.peer-%d" % i: self.paths[i] for i in range(options.peers)}
        self.peer_round = 0
        self.refresh_after = 0.0

    def peer_grants(self):
        result = run(self.cli + ["status", "--json"])
        result.check_returncode()
        outcome = json.loads(result.stdout)["outcome"]
        if outcome["type"] != "status" or outcome["summary"].get("omitted_open", 0):
            raise ValueError("status did not return a complete list of open admissions")
        grants = {}
        for key, lease in outcome["state"]["leases"].items():
            owner = lease["session_id"]
            if owner in self.peers and lease["status"] == "active":
                if owner in grants or lease["paths"] != [self.peers[owner]]:
                    raise ValueError("peer holds more than its one declared file: " + owner)
                grants[owner] = key
        return grants

    def mutation(self, args, request, expected):
        result = run(self.cli + args + ["--request-id", request, "--json"])
        result.check_returncode()
        outcome = json.loads(result.stdout)["outcome"]
        if outcome["type"] != expected:
            raise ValueError(f"{request}: expected {expected}, saw {outcome['type']}")

    def ready_peers(self, fresh=False):
        grants = self.peer_grants()
        if not fresh and grants.keys() == self.peers.keys() and time.monotonic() < self.refresh_after:
            return grants
        # Renew outside the timer, while the old grants still have ample time.
        # Checking their IDs after the sample catches even an unexpected expiry.
        started = time.monotonic()
        self.peer_round += 1

        def hold(owner):
            if owner in grants:
                lease = grants[owner]
                self.mutation(["complete", owner, lease], "bench-finish-" + lease, "completed")
            args = ["admit", owner, self.peers[owner], "--ttl-ms", "60000"]
            self.mutation(args, f"bench-hold-{self.peer_round}-{owner}", "admitted")

        with ThreadPoolExecutor(max_workers=4) as workers:
            list(workers.map(hold, sorted(self.peers)))
        grants = self.peer_grants()
        if grants.keys() != self.peers.keys():
            raise ValueError(f"expected {len(self.peers)} active peer grants, saw {len(grants)}")
        self.refresh_after = started + 20
        return grants

    def start_peers(self):
        self.mutation(["workspace", "add", "bench", self.root], "bench-workspace", "workspace")
        for owner in self.peers:
            self.mutation(["session", "start", owner, "bench"], "bench-register-" + owner, "session")
        return self.ready_peers()

    def event(self, session, name, tool=None, path=None, call=None):
        body = {"session_id": session, "cwd": self.root, "hook_event_name": name, "prompt": "benchmark"}
        if tool:
            body.update(
                tool_name=tool,
                tool_use_id=call,
                tool_input={"file_path": os.path.join(self.root, path), "content": "x"},
            )
        if name == "PostToolUse":
            body["tool_response"] = {"success": True}
        return json.dumps(body).encode()

    def timed(self, path, args, data=None, expect=None):
        start = time.perf_counter()
        result = run(args, data=data)
        elapsed = (time.perf_counter() - start) * 1000
        if result.returncode != 0:
            raise SystemExit("%s: %s failed: %s" % (path, args[1:3], result.stderr.decode()[-400:]))
        found = coverage(result.stderr)
        if expect and found == "timeout":
            self.timeouts[path] += 1
        elif expect and found not in expect:
            raise SystemExit("%s: coverage %r, wanted one of %s" % (path, found, expect))
        self.last_coverage[path] = found or "ok"
        self.results[path].append(elapsed)

    def sample(self, i):
        peers = self.ready_peers()
        target = self.clean[i % len(self.clean)]
        self.timed("process_floor", [self.langspan, "--version"])
        self.timed("prompt", self.hook, self.event(ME, "UserPromptSubmit"), ("briefed", "no_briefing"))
        read = self.event(ME, "PostToolUse", "Read", target, "r%d" % i)
        self.timed("read", self.hook, read, ("read_recorded",))
        missed = self.timeouts["write_check"]
        check = self.event(ME, "PreToolUse", "Write", target, "w%d" % i)
        self.timed("write_check", self.hook, check, ("admitted",))
        finished = ("observed",) if self.timeouts["write_check"] == missed else ("observed", "observed_unadmitted")
        self.timed("write_done", self.hook, self.event(ME, "PostToolUse", "Write", target, "w%d" % i), finished)
        self.timed("status", self.cli + ["status"])
        self.timed("status_mine", self.cli + ["status", "--mine", "--session", "claude-code." + ME, "--root", self.root])

        if self.peer_grants() != peers:
            raise ValueError(f"active peer grants changed during sample {i}")

    def report(self):
        return {
            "langspan": os.path.basename(self.langspan),
            "version": run([self.langspan, "--version"]).stdout.decode().strip(),
            "paths": {name: dict(summary(self.results[name]), timeouts=self.timeouts[name]) for name in PATHS},
        }

    def close(self):
        if self.daemon:
            self.daemon.terminate()
            self.daemon.wait(timeout=10)
        shutil.rmtree(self.base, ignore_errors=True)


MAX_UNIX_SOCKET_BYTES = 100


def validate_base_socket_path(base, prefix):
    if os.name == "nt":
        return
    resolved = os.path.realpath(base)
    sample = os.path.join(resolved, prefix + "X" * 8, "s", "daemon.sock")
    size = len(sample.encode("utf-8"))
    if size > MAX_UNIX_SOCKET_BYTES:
        raise SystemExit(
            f"--base {base!r} resolves to a {size}-byte daemon.sock path "
            f"(limit {MAX_UNIX_SOCKET_BYTES} bytes on Unix); pass a shorter --base"
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--langspan", action="append", required=True, help="a build to time; repeat to compare")
    parser.add_argument("--base", required=True, help="directory for the temporary repositories and state")
    parser.add_argument("--files", type=int, default=20000)
    parser.add_argument("--dirty", type=int, default=300)
    parser.add_argument("--peers", type=int, default=20)
    parser.add_argument("--samples", type=int, default=100)
    parser.add_argument("--rows", action="store_true", help="print every sample as a JSON line on stderr")
    options = parser.parse_args()
    if options.dirty < options.peers or options.files <= options.dirty:
        raise SystemExit("need --peers <= --dirty < --files")
    validate_base_socket_path(options.base, "hp")
    arms = []
    try:
        for langspan in options.langspan:
            arm = Arm(langspan, options.base, options)
            arms.append(arm)
            arm.start_peers()
        for i in range(options.samples):
            for number, arm in enumerate(arms):
                arm.sample(i)
                if options.rows:
                    for name in PATHS:
                        row = {"build": number, "path": name, "sample": i, "ms": round(arm.results[name][-1], 3)}
                        row["coverage"] = arm.last_coverage[name]
                        print(json.dumps(row), file=sys.stderr)
        report = {
            "machine": platform.machine(),
            "system": platform.system() + " " + platform.release(),
            "files": options.files,
            "dirty": options.dirty,
            "peers": options.peers,
            "builds": [arm.report() for arm in arms],
        }
        print(json.dumps(report, indent=2))
    finally:
        for arm in arms:
            arm.close()


if __name__ == "__main__":
    main()
