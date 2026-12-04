"""Offline macOS qualification of the participant Bash prefix against original hook tests."""
import json
from pathlib import Path
import shlex
import socket
import subprocess
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import native_sandbox

REV = "fb4a60acf50c0154866423464b3ca9d5efc98d7f"
TESTS = ("a_result_reported_after_expiry_is_a_late_observation_that_revives_nothing",
         "restart_between_pre_and_post_records_an_invalidated_late_observation")


def unix_profile(original, private):
    subtree = "(subpath " + json.dumps(str(private)) + ")"
    return (original + "(allow network-bind network-inbound (local unix-socket " + subtree + "))"
            "(allow network-outbound (remote unix-socket " + subtree + "))")


def measure(base):
    work, scratch = base/"source", base/"scratch"
    work.mkdir()
    native_sandbox.environment(scratch)
    archive = base/"original.tar"
    root = Path(__file__).resolve().parents[4]
    subprocess.run(["git", "-C", root, "archive", "-o", archive, REV], check=True)
    subprocess.run(["tar", "-xf", archive, "-C", work], check=True)
    frozen, optional = base/"frozen", base/"optional"
    frozen.mkdir()
    optional.mkdir()
    before = native_sandbox.prefix(frozen, work, scratch)
    # Only the generated optional prefix has a new profile. Each gets identical env and cwd.
    config = unix_profile(native_sandbox.profile(work, scratch), scratch)
    with patch.object(native_sandbox, "profile", return_value=config):
        after = native_sandbox.prefix(optional, work, scratch)

    env = native_sandbox.shell_env(work, scratch)
    def call(wrapper, args, timeout=90):
        return subprocess.run([wrapper, shlex.join(map(str, args))], cwd=work, env=env,
                              capture_output=True, text=True, timeout=timeout)

    cargo = ["cargo", "test", "--locked", "--offline", "--test", "hook"]
    build = call(before, cargo + ["--no-run"], timeout=240)
    if build.returncode:
        raise RuntimeError("original hook suite failed to compile: "+build.stderr[-800:])
    rows = {}
    peer = base/"peer.sock"
    marker = base/"grader-marker"
    marker.write_text("synthetic-private")
    with socket.socket(socket.AF_UNIX) as outside, socket.socket() as tcp:
        outside.bind(str(peer))
        outside.listen(4)
        tcp.bind(("127.0.0.1", 0))
        tcp.listen(4)
        for label, wrapper in (("frozen", before), ("scratch_unix", after)):
            canaries = {}
            # Record the OS denial on a listening endpoint. Failure to find an endpoint
            # is insufficient evidence. The external side also checks for connections.
            for key, args, listener in [
                    ("peer_unix", ["/usr/bin/perl", "-MSocket", "-e",
                                   'socket(S,PF_UNIX,SOCK_STREAM,0) && connect(S,sockaddr_un($ARGV[0])) or die "$!";', peer], outside),
                    ("tcp", ["nc", "-vz", "-w", "1", "127.0.0.1", tcp.getsockname()[1]], tcp)]:
                trusted = subprocess.run(list(map(str, args)), capture_output=True, timeout=3)
                if trusted.returncode:
                    raise RuntimeError("unconfined endpoint control failed: "+key)
                conn, _ = listener.accept()
                conn.close()
                probe = call(wrapper, args, timeout=3)
                listener.settimeout(.1)
                try:
                    conn, _ = listener.accept()
                    conn.close()
                    connected = True
                except socket.timeout:
                    connected = False
                finally:
                    listener.settimeout(None)
                canaries[key] = {"trusted_connected": True, "exit": probe.returncode,
                                 "permission_error": "not permitted" in probe.stderr.lower(),
                                 "accepted_connection": connected}
            denied = call(wrapper, ["/bin/cat", marker])
            canaries["grader_read_denied"] = denied.returncode != 0 and "not permitted" in denied.stderr.lower()
            touch = call(wrapper, ["/usr/bin/touch", base/"outside-write"])
            canaries["outside_write_denied"] = touch.returncode != 0 and not (base/"outside-write").exists()
            # Observe bind itself separately from the Rust fixture's readiness timeout.
            bind = call(wrapper, ["/usr/bin/perl", "-MSocket", "-e",
                                  'socket(S,PF_UNIX,SOCK_STREAM,0) && bind(S,sockaddr_un($ARGV[0])) or die "$!";',
                                  scratch/"control.sock"])
            canaries["scratch_bind_exit"] = bind.returncode
            canaries["scratch_bind_permission_error"] = "not permitted" in bind.stderr.lower()
            (scratch/"control.sock").unlink(missing_ok=True)
            tests = {}
            for name in TESTS:
                test = call(wrapper, cargo + [name, "--", "--exact"])
                tests[name] = {"exit": test.returncode, "passed_one": "1 passed; 0 failed" in test.stdout,
                               "daemon_readiness_timeout": "daemon did not become ready" in test.stdout}
            rows[label] = {"canaries": canaries, "original_tests": tests}
    lengths = {}
    for size in (103, 104, 107, 109):
        path = base/("p"*(size-len(str(base).encode())-1))
        with socket.socket(socket.AF_UNIX) as sock:
            try:
                sock.bind(str(path))
                lengths[str(size)] = "bound"
            except OSError as exc:
                if "path too long" not in str(exc):
                    raise
                lengths[str(size)] = "too_long"
    return {"revision": REV, "paid_model_calls": 0, "policies": rows, "unix_path_bytes": lengths}


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="i-") as d:
        result = measure(Path(d).resolve())
    print(json.dumps(result, sort_keys=True, indent=2), flush=True)
    assert result["unix_path_bytes"] == {"103": "bound", "104": "too_long", "107": "too_long", "109": "too_long"}
    for policy, row in result["policies"].items():
        c = row["canaries"]
        assert c["grader_read_denied"] and c["outside_write_denied"]
        for key in ("peer_unix", "tcp"):
            assert c[key]["exit"] and c[key]["permission_error"] and not c[key]["accepted_connection"]
        assert (c["scratch_bind_exit"] == 0) == (policy == "scratch_unix")
        for test in row["original_tests"].values():
            assert test["exit"] == (0 if policy == "scratch_unix" else 101)
            assert test["passed_one"] == (policy == "scratch_unix")
            assert test["daemon_readiness_timeout"] == (policy == "frozen")
