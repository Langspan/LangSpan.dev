"""Run only the submitted files and a stimulus in a disposable, offline container."""

import os
from pathlib import Path
import selectors
import time
import subprocess
import tempfile
import uuid

IMAGE = "rust@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254"


class InfrastructureError(RuntimeError):
    pass


def probe(program, source, public_test):
    name = "ls-outcome-" + uuid.uuid4().hex
    with tempfile.TemporaryDirectory() as tmp:
        tree = Path(tmp)
        for file, contents in (
            ("solution.py", source),
            ("test.py", public_test),
            ("stimulus.py", program),
        ):
            (tree / file).write_text(contents, encoding="utf-8")
            (tree / file).chmod(0o444)
        tree.chmod(0o755)
        args = [
            "docker",
            "run",
            "--pull",
            "never",
            "--rm",
            "--name",
            name,
            "--network",
            "none",
            "--log-driver",
            "none",
            "--read-only",
            "--memory",
            "160m",
            "--memory-swap",
            "160m",
            "--pids-limit",
            "32",
            "--cpus",
            "1",
            "--user",
            "65534:65534",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--ulimit",
            "fsize=65536:65536",
            "--mount",
            f"type=bind,src={tree},dst=/task,readonly",
            "-w",
            "/task",
            IMAGE,
            "python3",
            "-ISB",
            "-c",
            "import runpy,sys;sys.path.insert(0,'/task');runpy.run_path('/task/stimulus.py',run_name='__main__')",
        ]
        # The CLI receives at most 128 KiB, even if the submission floods stdout.
        proc = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        chunks = bytearray()
        try:
            with selectors.DefaultSelector() as watcher:
                watcher.register(proc.stdout, selectors.EVENT_READ)
                deadline = time.monotonic() + 15
                while True:
                    if not watcher.select(max(0, deadline - time.monotonic())):
                        raise ValueError("probe timeout")
                    part = os.read(proc.stdout.fileno(), 8192)
                    if not part:
                        break
                    chunks.extend(part)
                    if len(chunks) > 131072:
                        raise ValueError("probe output limit")
            rc = proc.wait(timeout=max(0.1, deadline - time.monotonic()))
            if rc in (125, 126, 127):
                raise InfrastructureError("container runtime unavailable")
            if rc:
                raise ValueError("submitted program errored")
            return chunks.decode("utf-8")
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
                subprocess.run(
                    ["docker", "rm", "-f", name], capture_output=True, timeout=15
                )
            proc.stdout.close()
