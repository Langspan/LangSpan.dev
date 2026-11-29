"""Run an interactive `claude` in a pseudo-terminal and type one prompt (issue #59).

usage: pty_claude_typed.py DIR MARKER PROMPT

Unlike pty_claude.py, the prompt is typed into the running session, so an
`@server:resource` mention attaches the MCP resource the way a person's
would. It accepts only the folder-trust prompt, prints the session's output
once MARKER has appeared after the prompt was sent (or after 90 s), then
exits the session.
"""
import os, pty, re, select, signal, sys, time

directory, marker, prompt = sys.argv[1:4]
pid, fd = pty.fork()
if pid == 0:
    os.chdir(directory)
    os.environ.pop("CLAUDE_CODE_ENTRYPOINT", None)
    os.execvp("claude", ["claude"])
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
    time.sleep(0.05)
pump(2)
sent = len(flat())
os.write(fd, b"\r")
start = time.time()
while time.time() - start < 90:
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
