"""Run an interactive `claude` with LangSpan's channel loaded (issue #21).

usage: pty_claude_push.py DIR READY_FILE MARKER PROMPT [CLAUDE_ARG...]

Starts `claude CLAUDE_ARG... PROMPT` in DIR in a pseudo-terminal. It answers
no prompt itself: until the session shows READY (spelled in two parts by the
prompt), the screen is copied to this terminal and this terminal's keys to
the session, so the person running the test answers Claude Code's
folder-trust prompt and its warning about development channels. Then it
writes READY_FILE, waits until MARKER has appeared (or 180 s), prints what
the session showed, and ends the session. Without a terminal it stops, since
nobody could answer.
"""
import os, pty, re, select, signal, sys, time

directory, ready_file, marker, prompt = sys.argv[1:5]
extra = sys.argv[5:]
try:
    tty = os.open("/dev/tty", os.O_RDWR)
except OSError:
    sys.exit("pty_claude_push: no terminal; a person must answer Claude Code's startup prompts")
pid, fd = pty.fork()
if pid == 0:
    os.chdir(directory)
    os.environ.pop("CLAUDE_CODE_ENTRYPOINT", None)
    os.execvp("claude", ["claude", *extra, prompt])
out = b""


def flat():
    clean = re.sub(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07", b"", out)
    return " ".join(clean.decode("utf-8", "replace").split())


def pump(seconds, until, relay):
    global out
    end = time.time() + seconds
    while time.time() < end and not until():
        ready = select.select([fd, tty] if relay else [fd], [], [], 0.5)[0]
        if fd in ready:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                return
            out += chunk
            if relay:
                os.write(tty, chunk)
        if tty in ready:
            os.write(fd, os.read(tty, 1024))


os.write(tty, b"\r\n[pty_claude_push] Answer Claude Code's prompts below; the test continues by itself after.\r\n")
pump(300, lambda: "READYTOWAIT" in flat().replace(" ", ""), True)
os.write(tty, b"\r\n[pty_claude_push] Session ready; waiting for the pushed message.\r\n")
with open(ready_file, "w") as f:
    f.write(str(time.time()))
seen = len(flat())
pump(180, lambda: marker in flat()[seen:], False)
time.sleep(2)
os.write(fd, b"/exit")
time.sleep(1)
os.write(fd, b"\r")
for _ in range(100):
    if os.waitpid(pid, os.WNOHANG)[0]:
        break
    time.sleep(0.1)
else:
    os.kill(pid, signal.SIGKILL)
    os.waitpid(pid, 0)
print(flat())
