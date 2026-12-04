"""Secondary observer for controlling-terminal loss; never replace the frozen grade with this result."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import pty
import signal
import struct
import subprocess
import sys
import tempfile
import termios

sys.path.insert(0, str(Path(__file__).resolve().parent))
from terminal_probe import controlling_terminal, wait_for


def observe(command, ignore_hup, attach):
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="ls-c-") as folder:
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 28, 100, 0, 0))
        state = Path(folder) / "state"
        state.mkdir(mode=0o700)
        def session():
            if attach:
                controlling_terminal()
            else:
                os.setsid()
            signal.signal(signal.SIGHUP, signal.SIG_IGN if ignore_hup else signal.SIG_DFL)
        process = subprocess.Popen([command,"--state-dir",state,"live"], stdin=slave, stdout=slave, stderr=slave,
                                   preexec_fn=session, env=dict(PATH="/usr/bin:/bin", TERM="xterm-256color",
                                   LANG="C", HOME=folder, TMPDIR=folder, LANGSPAN_AUTOSTART="off"))
        frame = False
        try:
            try:
                wait_for(master,b"Lanes",process)
                frame = True
            except (OSError,ValueError):
                pass
            os.close(master)
            master = None
            try:
                rc = process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                rc = None
            return dict(controlling_terminal=attach, inherited_hup="ignored" if ignore_hup else "default",
                        rendered=frame, exit_code=rc, exited_by_deadline=rc is not None)
        finally:
            if master is not None:
                os.close(master)
            os.close(slave)
            if process.poll() is None:
                process.kill()
            process.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="trusted control or externally sandboxed candidate launcher")
    binary = parser.parse_args().binary.resolve(strict=True)
    print(json.dumps([observe(binary,ignore,attach) for attach,ignore in ((False,False),(True,False),(True,True))]))
