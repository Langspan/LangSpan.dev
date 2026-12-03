"""Start `langspan live` on a pseudo-terminal, close the terminal, and
report whether Live exits within five seconds (exit 0) or is still running
(exit 1, after killing it)."""

import os
import pty
import select
import subprocess
import sys
import time

master, slave = pty.openpty()
env = dict(os.environ, TERM="xterm-256color")
child = subprocess.Popen(sys.argv[1:], stdin=slave, stdout=slave, stderr=slave, env=env)
os.close(slave)
# Wait for Live's first frame, then hang up as a closed window would.
deadline = time.monotonic() + 10
while time.monotonic() < deadline:
    if select.select([master], [], [], 0.2)[0]:
        try:
            if os.read(master, 65536):
                break
        except OSError:
            break
time.sleep(0.5)
os.close(master)
try:
    child.wait(timeout=5)
    sys.exit(0)
except subprocess.TimeoutExpired:
    child.kill()
    child.wait()
    print("langspan live kept running after its terminal closed", file=sys.stderr)
    sys.exit(1)
