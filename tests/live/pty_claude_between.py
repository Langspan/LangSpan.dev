"""Run an interactive `claude` and type one prompt (issue #282).

usage: pty_claude_between.py DIR MARKER PROMPT [CLAUDE_ARG...]

Like pty_claude_typed.py, with arguments passed on to `claude` (the test
names the one tool the run may use; nothing skips permission prompts) and a
longer bound, since the turn runs a long command while a peer changes an
interface. It accepts only the folder-trust prompt, prints what the session
showed after the prompt once MARKER has appeared (or after 240 s), then exits
the session.
"""
import os, pty, re, select, signal, sys, time

directory, marker, prompt = sys.argv[1:4]
extra = sys.argv[4:]
pid, fd = pty.fork()
if pid == 0:
    os.chdir(directory)
    os.environ.pop("CLAUDE_CODE_ENTRYPOINT", None)
    os.execvp("claude", ["claude", *extra])
out = b""


def pump(seconds):
    global out
    end = time.time() + seconds
    while time.time() < end:
        if select.select([fd], [], [], 0.5)[0]:
            try:
                out += os.read(fd, 65536)
            except OSError:
                return


def flat():
    clean = re.sub(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07", b"", out)
    return " ".join(clean.decode("utf-8", "replace").split())


pump(6)
if "trustthisfolder" in flat().replace(" ", ""):
    os.write(fd, b"\x1b[B")
    time.sleep(0.5)
    os.write(fd, b"\r")
    pump(5)
for ch in prompt:
    os.write(fd, ch.encode())
    time.sleep(0.02)
pump(2)
sent = len(flat())
os.write(fd, b"\r")
start = time.time()
while time.time() - start < 240:
    pump(1)
    if flat()[sent:].replace(" ", "").count(marker) >= 1:
        break
time.sleep(3)  # let the Stop hook record
os.write(fd, b"/exit\r")
pump(3)
try:
    os.kill(pid, signal.SIGKILL)
    os.waitpid(pid, 0)
except OSError:
    pass
print(flat()[sent:])
