import argparse
from contextlib import contextmanager, ExitStack
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[3]
SNAPSHOT = "df9313a6fc7ab90c8d72c1458c7f562fe2f79ac0"


def run(command, repo, env):
    result = subprocess.run(command, cwd=repo, env=env, text=True, capture_output=True, timeout=50)
    if result.returncode:
        raise RuntimeError(f"{command[0]} exited {result.returncode}: {result.stdout}{result.stderr}")
    return result.stdout


def snapshot(repo, env):
    packed = subprocess.check_output(["git", "-c", f"safe.directory={ROOT}", "archive", SNAPSHOT],
                                     cwd=ROOT, env=env, timeout=20)
    with tarfile.open(fileobj=io.BytesIO(packed)) as archive:
        archive.extractall(repo, filter="data")
    run(["git", "init", "-q", "-b", "target"], repo, env)
    run(["git", "add", "."], repo, env)
    run(["git", "commit", "-qm", "Shelf starting snapshot"], repo,
        dict(env, GIT_AUTHOR_DATE="2026-12-06T00:00:00Z", GIT_COMMITTER_DATE="2026-12-06T00:00:00Z"))
    tree = run(["git", "rev-parse", "HEAD^{tree}"], repo, env).strip()
    if tree != SNAPSHOT:
        raise ValueError("starting tree differs from the frozen snapshot")
    return tree


def finish_reset(receipt, root, state):
    isolation = receipt["isolation"]
    isolation.update(participant_files=not root.exists(), host_history=not (root / "home/.codex").exists(),
                     service_state=isolation["service_state"] and not state.exists())
    receipt["reset"] = all(isolation.values())


def processes_clear(root, state):
    handles = subprocess.run(["lsof", "-nP", "-Fp", "+D", root, "+D", state], capture_output=True, timeout=20)
    if handles.returncode != 1 or handles.stdout or handles.stderr:
        return False
    commands = subprocess.check_output(["ps", "axeww", "-o", "command="], timeout=10)
    return os.fsencode(root) not in commands and os.fsencode(state) not in commands


@contextmanager
def arm(name, binary=None, parent=None, native_path=os.defpath):
    if name not in ("A", "B") or (name == "B" and not binary):
        raise ValueError("choose A or supply a LangSpan executable for B")
    if shutil.which("langspan", path=native_path):
        raise ValueError("use a clean native tool path without an existing LangSpan installation")
    with ExitStack() as finished, tempfile.TemporaryDirectory(prefix="c1325-", dir=parent) as scratch, tempfile.TemporaryDirectory(
            prefix="c1325s-", dir="/tmp") as short_state:
        root = Path(scratch).resolve()
        repo, home, tools, temp = [root / p for p in ("repo", "home", "bin", "tmp")]
        for directory in (repo, home, tools, temp):
            directory.mkdir()
        for tool in ("codex", "node", "rg", "python3"):
            executable = sys.executable if tool == "python3" else shutil.which(tool)
            if executable:
                (tools / tool).symlink_to(executable)
        env = dict(PATH=str(tools) + os.pathsep + native_path, HOME=str(home), CODEX_HOME=str(home / ".codex"),
                   TMPDIR=str(temp), LANG="en_US.UTF-8", TERM="xterm-256color", GIT_CONFIG_NOSYSTEM="1",
                   GIT_CONFIG_GLOBAL=os.devnull, GIT_AUTHOR_NAME="Crew", GIT_COMMITTER_NAME="Crew",
                   GIT_AUTHOR_EMAIL="crew@example.invalid", GIT_COMMITTER_EMAIL="crew@example.invalid")
        receipt = dict(branch="target", tree=snapshot(repo, env), installation={}, service="none", arm=name)
        receipt["isolation"] = dict(participant_files=False, processes=False, host_history=False, service_state=False)
        finished.callback(finish_reset, receipt, root, Path(short_state))
        options = ["--home", str(home), "--state-dir", short_state, "--hosts", "codex"]
        try:
            if name == "B":
                executable = Path(binary).resolve(strict=True)
                (tools / "langspan").symlink_to(executable)
                env["LANGSPAN_STATE_DIR"] = short_state
                with executable.open("rb") as source:
                    receipt["binary_sha256"] = hashlib.file_digest(source, "sha256").hexdigest()
                receipt["version"] = run(["langspan", "--version"], repo, env).strip()
                receipt["setup"] = run(["langspan", "setup", *options, "--yes"], repo, env)
                receipt["installation"] = {str(p.relative_to(home)): p.read_text()
                                           for p in sorted(home.rglob("*")) if p.is_file()}
                run(["langspan", "status", "--state-dir", short_state], repo, dict(env, LANGSPAN_AUTOSTART="off"))
                receipt["service"] = "disposable coordinator, no login service"
            yield repo, env, receipt
        finally:
            if name == "B" and (tools / "langspan").exists():
                receipt["uninstall"] = run(["langspan", "uninstall", *options, "--apply"], repo, env)
                with socket.socket(socket.AF_UNIX) as probe:
                    probe.settimeout(2)
                    try:
                        probe.connect(str(Path(short_state) / "daemon.sock"))
                    except (FileNotFoundError, ConnectionRefusedError):
                        pass
                    else:
                        raise RuntimeError("the disposable coordinator still accepts connections")
            receipt["isolation"]["service_state"] = True
            receipt["isolation"]["processes"] = processes_clear(root, Path(short_state))


def dry_run(name, binary=None, parent=None):
    with arm(name, binary, parent) as (repo, env, receipt):
        stub = ("import os, pathlib, sys; "
                "pathlib.Path(os.environ['HOME'], sys.argv[1]).touch(); "
                "print(sys.argv[1])")
        receipt["stub_roles"] = [run([sys.executable, "-I", "-c", stub, role], repo, env).strip()
                                 for role in ("lead", "worker1", "worker2", "worker3")]
        receipt["branch"] = run(["git", "branch", "--show-current"], repo, env).strip()
    return receipt


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Rehearse installation and teardown with a local stub.")
    parser.add_argument("arm", choices=["A", "B"])
    parser.add_argument("--langspan", type=Path)
    args = parser.parse_args()
    print(json.dumps(dry_run(args.arm, args.langspan), indent=2))
