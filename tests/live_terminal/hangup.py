"""Require a rendered Live frame before closing its terminal and checking its exit."""

import fcntl
import os
import pty
import select
import struct
import subprocess
import sys
import termios
import time

master, slave = pty.openpty()
# The compact view has a distinct "Resize" message in its first frame.
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 4, 16, 0, 0))
env = dict(os.environ, TERM="xterm-256color")
try:
    child = subprocess.Popen(sys.argv[1:], stdin=slave, stdout=slave, stderr=slave, env=env)
finally:
    os.close(slave)
try:
    deadline = time.monotonic() + 10
    output = bytearray()
    while b"Resize" not in output:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
            sys.exit("Live did not draw its first frame")
        try:
            chunk = os.read(master, 65536)
        except OSError:
            chunk = b""
        if not chunk or child.poll() is not None:
            sys.exit("Live exited before the terminal closed")
        output.extend(chunk)
    if child.poll() is not None:
        sys.exit("Live exited before the terminal closed")
    os.close(master)
    master = None
    try:
        status = child.wait(timeout=5)
    except subprocess.TimeoutExpired:
        sys.exit("Live kept running after its terminal closed")
    if status != 0:
        sys.exit(f"Live exited with status {status} after its terminal closed")
finally:
    if master is not None:
        os.close(master)
    if child.poll() is None:
        child.kill()
    child.wait()
