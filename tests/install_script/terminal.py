"""Run the installer in a foreground terminal, also exercising piped shell source."""
import errno
import os
import pty
import select
import subprocess
import sys
import time

mode, script = sys.argv[1:]
pid, master = pty.fork()
if pid == 0:
    args = ["/bin/sh", "-c", 'cat "$1" | /bin/sh', "sh", script]
    if mode == "direct":
        args = ["/bin/sh", script]
    if mode == "background":
        # Put the install in a different job on this same controlling terminal.
        os._exit(subprocess.call(args, preexec_fn=os.setpgrp))
    if mode == "quiet":
        os.dup2(os.open(os.devnull, os.O_WRONLY), 1)
    if mode == "opt-out":
        os.environ["LANGSPAN_NO_SETUP"] = "1"
    if mode == "ci":
        os.environ["CI"] = "1"
    os.execv(args[0], args)

os.write(master, b"q\n")
try:
    deadline = time.monotonic() + 12
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
            raise TimeoutError("installer failed to finish in a terminal")
        try:
            chunk = os.read(master, 8192)
        except OSError as error:
            if error.errno != errno.EIO:
                raise
            break
        if not chunk:
            break
        sys.stdout.buffer.write(chunk)
finally:
    os.close(master)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
