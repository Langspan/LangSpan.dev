"""Require a rendered Live frame before closing its terminal and checking its exit."""

import fcntl
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import termios
import time

def wait_for_frame(master, child, marker):
    deadline = time.monotonic() + 10
    output = bytearray()
    while marker not in output:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
            sys.exit(f"Live did not render {marker!r}")
        try:
            chunk = os.read(master, 65536)
        except OSError:
            chunk = b""
        if not chunk or child.poll() is not None:
            sys.exit("Live exited before the terminal closed")
        output.extend(chunk)


master, slave = pty.openpty()
# The compact view has a distinct "Resize" message in its first frame.
size = (24, 60) if sys.argv[1] == "swarm" else (4, 16)
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", *size, 0, 0))
env = dict(os.environ, TERM="xterm-256color")
child = subprocess.Popen(sys.argv[2:], stdin=slave, stdout=slave, stderr=slave, env=env)
try:
    if sys.argv[1] == "swarm":
        wait_for_frame(master, child, b"claude-1")
        os.write(master, b"q")
        sys.exit(child.wait(timeout=5))
    wait_for_frame(master, child, b"Resize")
    if sys.argv[1] == "partial-key":
        os.write(master, bytes([0xC3]))
        # Let the parser consume the first byte before resizing. A blocking
        # second read would prevent the resize from reaching the screen.
        deadline = time.monotonic() + 5
        while struct.unpack("i", fcntl.ioctl(slave, termios.FIONREAD, bytes(4)))[0]:
            if time.monotonic() >= deadline:
                sys.exit("Live did not read the partial key")
            time.sleep(0.01)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
        child.send_signal(signal.SIGWINCH)
        wait_for_frame(master, child, b"Lanes")
        os.write(master, bytes([0xA9]))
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
    os.close(slave)
    if master is not None:
        os.close(master)
    if child.poll() is None:
        child.kill()
    child.wait()
