"""Drive the inline guide on a sized PTY and answer its cursor position queries."""

import errno
import fcntl
import json
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import termios
import time

master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", int(sys.argv[1]), 96, 0, 0))


def terminal_settings():
    # Darwin marks input for reprocessing on return to canonical mode.
    # A reader's readiness check settles that state without taking any bytes.
    if sys.platform == "darwin":
        select.select([slave], [], [], 0)
    return termios.tcgetattr(slave)


initial = terminal_settings()
steps = json.loads(sys.argv[2])
tail = b""
queries = b""


expected_status = int(sys.argv[3])
with subprocess.Popen(sys.argv[4:], stdin=slave, stdout=slave, stderr=slave) as child:
    try:
        deadline = time.monotonic() + 25
        while child.poll() is None or select.select([master], [], [], 0)[0]:
            if time.monotonic() > deadline:
                raise TimeoutError(f"guide did not finish; waiting for {steps[:1]}")
            if not select.select([master], [], [], .1)[0]:
                continue
            try:
                chunk = os.read(master, 65536)
            except OSError as error:
                if error.errno == errno.EIO:
                    break
                raise
            if not chunk:
                break
            sys.stdout.buffer.write(chunk)
            queries += chunk
            while b"\x1b[6n" in queries:
                _, queries = queries.split(b"\x1b[6n", 1)
                os.write(master, b"\x1b[15;1R")
            queries = queries[-3:]
            tail += chunk
            if steps and steps[0][0].encode() in tail:
                needle, keys = steps.pop(0)
                _, tail = tail.split(needle.encode(), 1)
                if keys in ("SIGTERM", "SIGINT", "SIGHUP"):
                    child.send_signal(getattr(signal, keys))
                else:
                    os.write(master, keys.encode())
    finally:
        if child.poll() is None:
            child.kill()
        child.wait()
    assert not steps, steps
    assert terminal_settings() == initial, "terminal attributes changed"
    os.close(slave)
    os.close(master)
    assert child.returncode == expected_status, (child.returncode, expected_status)
