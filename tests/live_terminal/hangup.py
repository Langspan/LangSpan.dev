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

def wait_exit(master, child, limit=5):
    deadline = time.monotonic() + limit
    while child.poll() is None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            sys.exit(f"Live did not exit within {limit}s")
        if select.select([master], [], [], min(0.05, remaining))[0]:
            try:
                os.read(master, 65536)
            except OSError:
                break
    return child.wait()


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
mode = sys.argv[1]
picker = mode == "picker-quit"
still = mode == "no-animation"
animated = mode == "input-during-effect"
size = (30, 100) if (picker or still or animated or mode == "swarm") else (4, 16)
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", *size, 0, 0))
env = dict(os.environ, TERM="xterm-256color", PATH="/usr/bin:/bin")
if still or animated:
    env.pop("NO_COLOR", None)
    env["COLORTERM"] = "truecolor"
    if still:
        env["LANGSPAN_NO_ANIMATION"] = "1"
    else:
        env.pop("LANGSPAN_NO_ANIMATION", None)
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
def set_ctty():
    os.setsid()
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


child = subprocess.Popen(
    sys.argv[2:],
    stdin=slave,
    stdout=slave,
    stderr=slave,
    env=env,
    preexec_fn=set_ctty if (still or animated) else None,
)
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
    if still:
        wait_for_frame(master, child, b"up to date")
        settle = time.monotonic() + 0.5
        while time.monotonic() < settle and select.select([master], [], [], 0.05)[0]:
            os.read(master, 65536)
        extra = bytearray()
        observe = time.monotonic() + 0.6
        while time.monotonic() < observe:
            rem = observe - time.monotonic()
            if rem > 0 and select.select([master], [], [], rem)[0]:
                chunk = os.read(master, 65536)
                if not chunk:
                    break
                extra.extend(chunk)
        empty_frame = b"\x1b[39m\x1b[49m\x1b[59m\x1b[0m\x1b[?25l"
        redraws = bytes(extra).replace(empty_frame, b"")
        if redraws:
            sys.exit(
                f"LANGSPAN_NO_ANIMATION=1 must keep the terminal still (got {len(redraws)} bytes of animation redraws); "
                "disable shimmer, blink and motion when LANGSPAN_NO_ANIMATION is set"
            )
        os.write(master, b"?")
        wait_for_frame(master, child, b"Look closer")
        while select.select([master], [], [], 0.05)[0]:
            os.read(master, 65536)
        os.write(master, b"\x1b")
        wait_for_frame(master, child, b"watch a refusal happen")
        while select.select([master], [], [], 0.05)[0]:
            os.read(master, 65536)
        os.write(master, b"q")
        status = wait_exit(master, child)
        if status != 0:
            sys.exit(f"Live exited with status {status} after input under LANGSPAN_NO_ANIMATION=1")
        sys.exit(0)
    if animated:
        wait_for_frame(master, child, b"up to date")
        wait_for_frame(master, child, b"\x1b[38;2;")
        os.write(master, b"?")
        started = time.monotonic()
        wait_for_frame(master, child, b"Look closer")
        elapsed = time.monotonic() - started
        if elapsed >= 2.0:
            sys.exit(
                f"Live blocked input for {elapsed:.2f}s during an active animation effect; "
                "handle keys on the next tick without blocking on effects"
            )
        while select.select([master], [], [], 0.05)[0]:
            os.read(master, 65536)
        os.write(master, b"\x1b")
        wait_for_frame(master, child, b"watch a refusal happen")
        while select.select([master], [], [], 0.05)[0]:
            os.read(master, 65536)
        os.write(master, b"q")
        status = wait_exit(master, child)
        if status != 0:
            sys.exit(f"Live exited with status {status} after input during animation")
        sys.exit(0)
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
