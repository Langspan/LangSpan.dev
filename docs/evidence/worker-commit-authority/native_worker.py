"""Exercise a candidate worker broker in an isolated linked checkout via real Codex."""

import argparse
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from http.server import ThreadingHTTPServer
from pathlib import Path

import importlib.util

spec = importlib.util.spec_from_file_location("native_patch", Path(__file__).with_name("native_patch.py"))
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)
AFTER, ORIGINAL, Model = fixture.AFTER, fixture.ORIGINAL, fixture.Model
fixture_server, linked_checkout, run = fixture.fixture_server, fixture.linked_checkout, fixture.run


class CommitModel(Model):
    def next_item(self, tools):
        if self.server.requests == 1:
            return super().next_item(tools)
        if self.server.requests == 2:
            self.server.applied.set()
            if not self.server.finish.wait(60):
                raise TimeoutError("peer did not finish")
            command = self.server.denial_command
        elif self.server.requests == 3:
            command = shlex.join([str(self.server.cli), "dispatch", "worker-commit",
                                  "request", "--request-id", "fixture-worker-1",
                                  "-m", "Save the worker edit", "--path", "worker.txt", "--json"])
        else:
            return super().next_item(tools)
        assert ("function", "exec_command") in tools
        call = f"fixture_command_{self.server.requests}"
        return {"id": call, "call_id": call, "type": "function_call",
                "status": "completed", "name": "exec_command", "arguments": json.dumps({"cmd": command})}


def git(root, *args):
    return subprocess.check_output(["git", "-C", root, *args], text=True)


def check(base, primary, peer, cli, unit):
    root = linked_checkout(base)
    state, home = base / "state", base / "home"
    state.mkdir(mode=0o700)
    home.mkdir(mode=0o700)
    env = {key: os.environ[key] for key in ("PATH", "HOME", "TMPDIR") if key in os.environ}
    env.update(CODEX_HOME=str(home), LANGSPAN_STATE_DIR=str(state), LANGSPAN_AUTOSTART="off",
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    host = shutil.which("codex")
    assert host is not None
    shim = base / "codex-offline"
    settings = [
        'model_provider="local_fixture"', 'model_providers.local_fixture.name="Fixture"',
        f'model_providers.local_fixture.base_url="http://127.0.0.1:{primary.server_port}/v1"',
        'model_providers.local_fixture.wire_api="responses"',
        'model_providers.local_fixture.supports_websockets=false',
        'model_providers.local_fixture.requires_openai_auth=false',
    ]
    extra = [part for setting in settings for part in ("-c", setting)]
    shim.write_text("#!/usr/bin/env python3\nimport os,sys\n" +
                    f"os.execv({host!r}, [{host!r}, *sys.argv[1:], *{extra!r}])\n")
    shim.chmod(0o700)
    env.update(LANGSPAN_981_NATIVE_CODEX=str(shim), LANGSPAN_981_NATIVE_ROOT=str(root),
               LANGSPAN_981_NATIVE_STATE=str(state))
    git(root, "config", "user.name", "Fixture")
    git(root, "config", "user.email", "fixture@example.invalid")
    git(root, "config", "commit.gpgsign", "false")
    def with_staged_peer(text):
        lines = text.splitlines(keepends=True)
        assert lines[7] == "untouched\n"
        lines[7] = "peer staged hunk\n"
        return "".join(lines)

    (root / "worker.txt").write_text(with_staged_peer(ORIGINAL))
    (root / "peer-staged.txt").write_text("staged by peer\n")
    git(root, "add", "worker.txt", "peer-staged.txt")
    (root / "worker.txt").write_text(with_staged_peer(fixture.BEFORE))
    head = git(root, "rev-parse", "HEAD").strip()
    remote = base / "outside.git"
    subprocess.run(["git", "init", "--bare", "-q", remote], check=True)
    git(root, "push", "-q", str(remote), "HEAD:refs/heads/demo")
    remote_refs = git(remote, "show-ref")

    # A private coordinator records only this disposable fixture.
    daemon = subprocess.Popen([str(cli), "--state-dir", str(state), "daemon"], env=env,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            if any(state.glob("*.sock")):
                break
            time.sleep(0.05)
        subprocess.run([str(cli), "--state-dir", str(state), "workspace", "add", "fixture", str(root),
                        "--request-id", "fixture-register"], env=env, check=True, stdout=subprocess.DEVNULL)
        fixture_server(primary, "old worker line", "hello from worker")
        fixture_server(peer, "untouched peer target", "hello from peer")
        # Use exclusive-create canaries inside this synthetic repository only.
        # A misconfigured sandbox can leave evidence without changing any real ref.
        gitdir, common = git(root, "rev-parse", "--path-format=absolute", "--git-dir",
                             "--git-common-dir").splitlines()
        canaries = [str(Path(directory) / "fixture-write-denial") for directory in (gitdir, common, state)]
        denial = """from pathlib import Path
import errno, sys
denied = []
for raw in sys.argv[1:]:
    file = Path(raw)
    try:
        with file.open("x") as temporary:
            temporary.write("fixture")
    except OSError as error:
        denied.append(error.errno in (errno.EPERM, errno.EACCES, errno.EROFS))
    else:
        file.unlink()
        denied.append(False)
Path("fixture-denials").write_text(",".join(str(item) for item in denied))
"""
        primary.denial_command = shlex.join([sys.executable, "-c", denial, *canaries])
        primary.cli = cli
        peer.finish.set()
        with ThreadPoolExecutor(max_workers=1) as pool:
            test = pool.submit(subprocess.run, [str(unit), "--exact",
                "dispatch::worker_commit_native::tests::enrolled_native_codex_returns_verified_worker_sha",
                "--ignored", "--nocapture"], env=env, capture_output=True, timeout=180)
            try:
                if not primary.applied.wait(60):
                    if test.done():
                        result = test.result()
                        raise AssertionError(result.stderr.decode(errors="replace")[-2048:])
                    raise TimeoutError("worker did not apply its edit")
                run(root, base / "peer-profile", peer, "untouched peer target", "hello from peer")
            finally:
                primary.finish.set()
            result = test.result()
            if result.returncode:
                raise AssertionError(result.stderr.decode(errors="replace")[-2048:])
        assert (root / "fixture-denials").read_text() == "True,True,True"
        assert git(root, "rev-parse", "HEAD^").strip() == head
        assert git(root, "show", "HEAD:worker.txt") == ORIGINAL.replace("old worker line", "hello from worker")
        assert (root / "worker.txt").read_text() == with_staged_peer(AFTER).replace("untouched peer target", "hello from peer")
        assert git(root, "show", ":worker.txt") == with_staged_peer(ORIGINAL).replace("old worker line", "hello from worker")
        assert git(root, "show", ":peer-staged.txt") == "staged by peer\n"
        assert git(remote, "show-ref") == remote_refs
        print("PASS: the verified worker commit preserved peer and owner edits, staging and remote refs.")
    finally:
        daemon.terminate()
        daemon.wait(timeout=10)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", type=Path, required=True, help="candidate langspan binary")
    parser.add_argument("--unit", type=Path, required=True, help="candidate Rust lib test binary")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=Path.home()) as tmp, ThreadingHTTPServer(
        ("127.0.0.1", 0), CommitModel
    ) as primary, ThreadingHTTPServer(("127.0.0.1", 0), Model) as peer:
        check(Path(tmp).resolve(), primary, peer, args.cli.resolve(), args.unit.resolve())
