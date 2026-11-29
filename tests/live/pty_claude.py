"""Run an interactive `claude` session in a pseudo-terminal (issue #636).

usage: pty_claude.py DIR MARKER PROMPT

Starts `claude PROMPT` in DIR with a terminal, accepts the folder-trust
prompt, and prints everything the session wrote once MARKER has appeared in
its output (the prompts spell it in two parts), or
after 120 s. Then it ends the session.
"""
import os, pty, re, select, signal, sys, time

directory, marker, prompt = sys.argv[1:4]
pid, fd = pty.fork()
if pid == 0:
    os.chdir(directory)
    os.environ.pop("CLAUDE_CODE_ENTRYPOINT", None)
    os.execvp("claude", ["claude", prompt])
out = b""
start = time.time()
trusted = False
while time.time() - start < 60:
    ready, _, _ = select.select([fd], [], [], 1.0)
    if ready:
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            break
        if not chunk:
            break
        out += chunk
    text = re.sub(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07", b"", out).decode("utf-8", "replace")
    flat = " ".join(text.split())
    if flat.count(marker) >= 1:
        break
    if not trusted and "Enter" in flat and "trustthisfolder" in flat.replace(" ", ""):
        time.sleep(1)
        os.write(fd, b"\x1b[B")
        time.sleep(0.5)
        os.write(fd, b"\r")
        trusted = True
time.sleep(4)  # let the Stop hook record
os.write(fd, b"/exit")
time.sleep(1)
os.write(fd, b"\r")  # a clean exit runs the SessionEnd hook
done = False
for _ in range(100):
    if select.select([fd], [], [], 0.1)[0]:
        try:
            os.read(fd, 65536)
        except OSError:
            pass
    if os.waitpid(pid, os.WNOHANG)[0]:
        done = True
        break
if not done:
    os.kill(pid, signal.SIGKILL)
    os.waitpid(pid, 0)
print(" ".join(re.sub(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07", b"", out).decode("utf-8", "replace").split()))
