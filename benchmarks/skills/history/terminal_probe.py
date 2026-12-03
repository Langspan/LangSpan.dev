"""Controller-only native PTY checks for the historical Live hangup regression."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import tempfile
import termios
import time


def wait_for(master, marker, child):
    frame = bytearray()
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and child.poll() is None:
        if select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
            chunk = os.read(master, 65536)
            frame.extend(chunk)
            # A PTY carries bytes, but does not emulate a terminal's cursor query response.
            while b"\x1b[6n" in frame:
                frame[:] = frame.replace(b"\x1b[6n", b"", 1)
                os.write(master, b"\x1b[1;1R")
            if marker in frame:
                return
    raise ValueError("no_expected_frame")


def controlling_terminal():
    os.setsid()
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


def run(binary, gesture):
    with tempfile.TemporaryDirectory() as tmp:
        state = Path(tmp) / "state"
        state.mkdir(mode=0o700)
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 28, 100, 0, 0))
        proc = subprocess.Popen([binary, "--state-dir", state, "live"], cwd=tmp, stdin=slave,
                                stdout=slave, stderr=slave, start_new_session=gesture=="hangup",
                                preexec_fn=controlling_terminal if gesture=="quit" else None,
                                env={**os.environ, "TERM":"xterm-256color", "LANGSPAN_AUTOSTART":"off"})
        try:
            wait_for(master, b"Lanes", proc)
            if gesture == "quit":
                os.write(master, b"q")
                # Keep acting as a terminal while the app finishes its draw and restores it.
                # Otherwise a full PTY output buffer blocks the writer before it can handle q.
                deadline = time.monotonic() + 5
                while time.monotonic() < deadline and proc.poll() is None:
                    if select.select([master], [], [], 0.05)[0]:
                        chunk = os.read(master, 65536)
                        if b"\x1b[6n" in chunk:
                            os.write(master, b"\x1b[1;1R")
            else:
                os.close(master)
                master = None
            try:
                rc = proc.wait(timeout=5 if gesture == "hangup" else 0.25)
                return {"stimulus":gesture, "exit_code":rc, "passed":rc == 0}
            except subprocess.TimeoutExpired:
                return {"stimulus":gesture, "exit_code":None, "passed":False, "reason":"exit_deadline"}
        except (ValueError, OSError) as err:
            return {"stimulus":gesture, "passed":False, "reason":str(err) if isinstance(err, ValueError) else "pty_io"}
        finally:
            if master is not None:
                os.close(master)
            os.close(slave)
            if proc.poll() is None:
                proc.kill()
            proc.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    results = [run(args.binary.resolve(strict=True), stimulus) for stimulus in ("hangup", "quit")]
    print(json.dumps(results, sort_keys=True))
    raise SystemExit(0 if all(r["passed"] for r in results) else 1)
