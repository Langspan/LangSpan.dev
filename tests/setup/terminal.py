"""Run one CLI process on a pseudo-terminal with the supplied answers."""

import errno
import os
import pty
import select
import subprocess
import sys
import termios
import time

master, slave = pty.openpty()
attrs = termios.tcgetattr(slave)
attrs[3] &= ~termios.ECHO
termios.tcsetattr(slave, termios.TCSANOW, attrs)
with subprocess.Popen(sys.argv[2:], stdin=slave, stdout=slave, stderr=slave) as child:
    os.close(slave)
    os.write(master, sys.argv[1].encode())
    deadline = time.monotonic() + 30
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
                raise TimeoutError("guided setup did not exit")
            try:
                chunk = os.read(master, 8192)
            except OSError as error:
                if error.errno == errno.EIO:
                    break
                raise
            if not chunk:
                break
            sys.stdout.buffer.write(chunk)
    finally:
        os.close(master)
        if child.poll() is None:
            try:
                child.wait(timeout=1)
            except subprocess.TimeoutExpired:
                child.kill()
    sys.exit(child.wait())
