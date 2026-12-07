"""Require a rendered Live frame before closing its terminal and checking its exit."""

import fcntl
import os
from pathlib import Path
import pty
import select
import shutil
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
picker = sys.argv[1] == "picker-quit"
size = (30, 100) if picker or sys.argv[1] == "swarm" else (4, 16)
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", *size, 0, 0))
env = dict(os.environ, TERM="xterm-256color", PATH="/usr/bin:/bin")
if picker:
    state = Path(sys.argv[4])
    tmux = shutil.which("tmux")
    if not tmux:
        sys.exit("The Live picker fixture requires tmux")
    (state / "tmux").symlink_to(Path(tmux).resolve())
    marker = state / "probe-pid"
    for host in ("claude", "codex"):
        fake = state / host
        fake.write_text('#!/bin/sh\n[ "$1" = --version ] || exit 1\necho $$ > "$PROBE_PID"\nexec /bin/sleep 120\n')
        fake.chmod(0o700)
    env.update(PATH=f"{state}:/usr/bin:/bin", PROBE_PID=str(marker))
child = subprocess.Popen(sys.argv[2:], stdin=slave, stdout=slave, stderr=slave, env=env)
try:
    if picker:
        wait_for_frame(master, child, b"\x1b[?1049h")
        os.write(master, b"n")
        wait_for_frame(master, child, b"Lead:")
        deadline = time.monotonic() + 5
        while not marker.exists() or not marker.read_text().strip():
            if time.monotonic() >= deadline:
                sys.exit("fake host did not start its version probe")
            time.sleep(0.01)
        started = time.monotonic()
        os.write(master, b"q")
        status = child.wait(timeout=20)
        elapsed = time.monotonic() - started
        print(f"picker quit took {elapsed:.3f}s", file=sys.stderr)
        assert status == 0 and elapsed < 3, f"picker quit took {elapsed:.3f}s (status {status})"
        pid = int(marker.read_text())
        deadline = time.monotonic() + 2
        while True:
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                print(f"probe {pid} gone {time.monotonic() - started - elapsed:.3f}s after quit", file=sys.stderr)
                sys.exit(0)
            if time.monotonic() >= deadline:
                sys.exit("version probe survived picker exit")
            time.sleep(0.01)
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
    if picker and marker.exists() and marker.read_text().strip():
        try:
            os.kill(int(marker.read_text()), signal.SIGKILL)
        except ProcessLookupError:
            pass
    os.close(slave)
    if master is not None:
        os.close(master)
    if child.poll() is None:
        child.kill()
    child.wait()
