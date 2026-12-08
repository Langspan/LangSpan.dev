#!/usr/bin/env python3
"""Interface notice latency benchmark (issue #896, part of #881).

Times how soon a dependent's admission sees an interface change, against a
real coordinator over its Unix socket. Each sample is two requests, each on
a connection of its own as every client makes them:

- observe: one session's `observe_interface`, a changed signature in
  src/api.rs that lists src/main.rs as a dependent;
- admit: another session's `admit_tool` write to src/main.rs, which must
  come back `interface_held`, the hold that tells it of the change.

notice_to_hold is the time from sending the change to reading the hold. The
target is a p99 under 50 ms. A read-only `status` follows as a control: it
crosses the same socket and coordinator but commits nothing, so a tail the
two writes have and it lacks is the store's durable commit. No process starts inside a sample, so a hook's
own process start (see bench.py) is not in these numbers. --rows prints
every sample as a JSON line on stderr.

Run: python3 -I -B benchmarks/hot-path/notice_latency.py --langspan target/release/langspan --base DIR
"""

import argparse
import json
import os
import platform
import shutil
import socket
import subprocess
import sys
import tempfile
import time

STEPS = ("observe", "admit", "notice_to_hold", "status")
ENV = dict(os.environ, LANGSPAN_AUTOSTART="off")
TARGET_P99_MS = 50
CHANGE = {
    "name": "resize",
    "kind": "function",
    "change": "signature_changed",
    "before": "pub fn resize(width: u32) -> u32",
    "after": "pub fn resize(width: u32, height: u32) -> u32",
    "before_arity": {"min": 1, "max": 1, "receiver": False},
    "after_arity": {"min": 2, "max": 2, "receiver": False},
}


def percentile(values, fraction):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, int(round(fraction * (len(ordered) - 1)))))]


def call(path, request_id, command):
    frame = {"version": 10, "request_id": request_id, "command": command, "capabilities": ["interface_held"]}
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
        stream.settimeout(10)
        stream.connect(path)
        stream.sendall(json.dumps(frame).encode() + b"\n")
        reply = b""
        while not reply.endswith(b"\n"):
            chunk = stream.recv(65536)
            if not chunk:
                break
            reply += chunk
    return json.loads(reply)


def outcome(reply, step):
    kind = reply.get("outcome", {}).get("type")
    if kind is None:
        raise SystemExit("%s failed: %s" % (step, json.dumps(reply)[:400]))
    return kind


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
    parser.add_argument("--langspan", required=True, help="the build to time")
    parser.add_argument("--base", required=True, help="directory for the temporary workspace and state")
    parser.add_argument("--samples", type=int, default=1000)
    parser.add_argument("--rows", action="store_true", help="print every sample as a JSON line on stderr")
    options = parser.parse_args()
    validate_base_socket_path(options.base, "nl")
    langspan = os.path.abspath(options.langspan)
    base = tempfile.mkdtemp(prefix="nl", dir=options.base)
    root, state = os.path.join(base, "r"), os.path.join(base, "s")
    os.makedirs(os.path.join(root, "src"))
    # Let `langspan daemon` create `state` owner-only rather than pre-creating
    # it with `os.makedirs(..., mode=0o700)`, which ignores `mode` on Windows.
    for name, text in (("api.rs", "pub fn resize(width: u32) -> u32 {\n    width\n}\n"),
                       ("main.rs", "mod api;\nfn main() {\n    api::resize(1);\n}\n")):
        with open(os.path.join(root, "src", name), "w") as out:
            out.write(text)
    daemon = subprocess.Popen([langspan, "daemon", "--state-dir", state], env=ENV,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        cli = [langspan, "--state-dir", state]
        for _ in range(400):
            if subprocess.run(cli + ["status"], env=ENV, capture_output=True).returncode == 0:
                break
            time.sleep(0.05)
        else:
            raise RuntimeError("fixture coordinator did not become ready")
        for step, args in enumerate((["workspace", "add", "bench", root], ["session", "start", "changer", "bench"],
                                     ["session", "start", "dependent", "bench"])):
            done = subprocess.run(cli + args + ["--request-id", "setup-%d" % step], env=ENV, capture_output=True)
            if done.returncode != 0:
                raise SystemExit("%s failed: %s" % (" ".join(args), done.stderr.decode()[-400:]))
        sock = os.path.join(state, "daemon.sock")
        times = {step: [] for step in STEPS}
        observe = {"op": "observe_interface", "workspace_id": "bench", "path": "src/api.rs",
                   "changes": [CHANGE], "dependents": ["src/main.rs"]}
        for i in range(options.samples):
            admit = {"op": "admit_tool", "session_id": "dependent", "paths": ["src/main.rs"], "ttl_ms": 30000,
                     "operation": {"operation_id": "w%d" % i, "source": "bench", "tool": "Write",
                                   "input_digest": "%064x" % i}}
            start = time.perf_counter()
            seen = outcome(call(sock, "n%d" % i, observe), "observe")
            observed = time.perf_counter()
            held = outcome(call(sock, "a%d" % i, admit), "admit")
            done = time.perf_counter()
            outcome(call(sock, "s%d" % i, {"op": "status"}), "status")
            read = time.perf_counter() - done
            if seen != "interface_observed" or held != "interface_held":
                raise SystemExit("sample %d: observe gave %s and admit %s, wanted interface_observed and "
                                 "interface_held" % (i, seen, held))
            row = {"observe": observed - start, "admit": done - observed, "notice_to_hold": done - start,
                   "status": read}
            for step in STEPS:
                times[step].append(row[step] * 1000)
            if options.rows:
                print(json.dumps(dict({step: round(times[step][-1], 3) for step in STEPS}, sample=i)),
                      file=sys.stderr)
        report = {
            "machine": platform.machine(),
            "system": platform.system() + " " + platform.release(),
            "cpus": os.cpu_count(),
            "load_average": [round(load, 2) for load in os.getloadavg()],
            "version": subprocess.run([langspan, "--version"], capture_output=True).stdout.decode().strip(),
            "samples": options.samples,
            "target_p99_ms": TARGET_P99_MS,
            "steps": {step: {"p50_ms": round(percentile(times[step], 0.50), 2),
                             "p99_ms": round(percentile(times[step], 0.99), 2),
                             "max_ms": round(max(times[step]), 2)} for step in STEPS},
        }
        report["met"] = report["steps"]["notice_to_hold"]["p99_ms"] < TARGET_P99_MS
        print(json.dumps(report, indent=2))
    finally:
        daemon.terminate()
        daemon.wait(timeout=10)
        shutil.rmtree(base, ignore_errors=True)


if __name__ == "__main__":
    main()
