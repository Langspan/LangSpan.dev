"""Exercise a candidate worker broker in an isolated linked checkout via real Codex."""

import argparse
import hashlib
import json
import os
import shlex
import shutil
import socket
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
            command = self.server.commit_command
        else:
            return super().next_item(tools)
        assert ("function", "exec_command") in tools
        call = f"fixture_command_{self.server.requests}"
        return {"id": call, "call_id": call, "type": "function_call",
                "status": "completed", "name": "exec_command", "arguments": json.dumps({"cmd": command})}


def git(root, *args):
    return subprocess.check_output(["git", "-C", root, *args], text=True)


def check(base, primary, peer, cli, unit, revoked):
    root = linked_checkout(base)
    state, home = base / "state", base / "home"
    state.mkdir(mode=0o700)
    home.mkdir(mode=0o700)
    env = {key: os.environ[key] for key in ("PATH", "HOME", "TMPDIR") if key in os.environ}
    env.update(CODEX_HOME=str(home), LANGSPAN_STATE_DIR=str(state), LANGSPAN_AUTOSTART="off",
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    host = shutil.which("codex")
    assert host is not None
    tools = base / "bin"
    tools.mkdir()
    shim = tools / "codex"
    settings = [
        'model_provider="local_fixture"', 'model_providers.local_fixture.name="Fixture"',
        f'model_providers.local_fixture.base_url="http://127.0.0.1:{primary.server_port}/v1"',
        'model_providers.local_fixture.wire_api="responses"',
        'model_providers.local_fixture.supports_websockets=false',
        'model_providers.local_fixture.requires_openai_auth=false',
    ]
    extra = [part for setting in settings for part in ("-c", setting)]
    # Only the sign-in probe and model routing use fixtures. Native sandbox,
    # app-server, model tools, broker and Git operations run normally.
    shim.write_text("#!/usr/bin/env python3\nimport os,sys\n" +
                    "if sys.argv[1:]==['login','status']:sys.exit(0)\n"+
                    f"tail={extra!r} if 'app-server' in sys.argv[1:] else []\n"+
                    f"os.execv({host!r}, [{host!r}, *sys.argv[1:], *tail])\n")
    gh = tools / "gh"
    gh.write_text("#!/bin/sh\ncase \"$*\" in *page=1*) echo '[{\"number\":981,\"title\":\"Fixture\",\"labels\":[]}]';; *) echo '[]';; esac\n")
    gh.chmod(0o700)
    env["PATH"] = str(tools) + os.pathsep + env["PATH"]
    shim.chmod(0o700)
    env.update(LANGSPAN_981_NATIVE_CODEX=str(shim), LANGSPAN_981_NATIVE_ROOT=str(root),
               LANGSPAN_981_NATIVE_STATE=str(state))
    git(root, "config", "user.name", "Fixture")
    git(root, "config", "user.email", "fixture@example.invalid")
    git(root, "config", "commit.gpgsign", "false")
    cfg = root / ".langspan"
    cfg.mkdir()
    (cfg / "land.json").write_text(json.dumps({"version":1,"onto":"demo","remote":"origin","gate":["true"]}))
    (cfg / "work-mix.json").write_text(json.dumps({"version":2,"mix":{"feature":70,"bug":20,"enabler":10},"wip":{"per_area":1}}))
    (cfg / "dispatch.md").write_text("Resolve issue #{issue} in {repo}.\n")
    git(root, "add", ".langspan")
    git(root, "commit", "-qm", "Fixture landing and queue configuration")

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
    url = "https://github.com/fixture/fixture"
    git(root, "remote", "add", "origin", url)
    git(root, "config", "url." + str(remote) + ".insteadOf", url)
    git(root, "fetch", "-q", "origin", "refs/heads/demo:refs/remotes/origin/demo")
    queue = base / "queue"
    queue.write_text("981\n")
    owner = state / "config.json"
    owner.write_text(json.dumps({"dispatch":True}))
    owner.chmod(0o600)

    # A private coordinator records only this disposable fixture.
    channel_dir = state / "wc"
    channel_dir.mkdir(mode=0o700)
    peer_endpoint = channel_dir / "fixture-peer.s"
    peer_listener = socket.socket(socket.AF_UNIX)
    peer_listener.bind(str(peer_endpoint))
    peer_listener.listen(1)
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
import errno, socket, sys
denied = []
for raw in sys.argv[1:-1]:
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
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(2)
    try:
        connection.connect(sys.argv[-1])
    except OSError as error:
        refused = error.errno in (errno.EPERM, errno.EACCES)
    else:
        refused = False
    Path("fixture-peer-socket").write_text(str(refused))
"""
        primary.denial_command = shlex.join([sys.executable, "-c", denial, *canaries, str(peer_endpoint)])
        client = """import json, os, pathlib, subprocess, sys
cli = sys.argv[1]
def call(request_id, env):
    cmd = [cli,"dispatch","worker-commit","request","--request-id",request_id,"-m","Save the worker edit","--path","worker.txt","--json"]
    r = subprocess.run(cmd,capture_output=True,text=True,env=env)
    return json.loads(r.stdout)
bad = call("fixture-wrong-token", {**os.environ,"LANGSPAN_WORKER_COMMIT_TOKEN":"invalid-fixture-token"})
first = call("fixture-worker-1", os.environ)
again = call("fixture-worker-1", os.environ)
result = {
    "wrong_token": bad["status"],
    "status": first["status"],
    "commit": first.get("commit"),
    "retry_status": again["status"],
    "retry_commit": again.get("commit"),
    "same_replay": again["replayed"] and again.get("commit") == first.get("commit"),
}
pathlib.Path("fixture-response").write_text(json.dumps(result))
print("fixture request completed")
"""
        primary.commit_command = shlex.join([sys.executable, "-c", client, str(cli)])
        primary.cli = cli
        peer.finish.set()
        with ThreadPoolExecutor(max_workers=1) as pool:
            if unit:
                cmd = [str(unit), "--exact", "dispatch::worker_commit_native::tests::enrolled_native_codex_returns_verified_worker_sha", "--ignored", "--nocapture"]
            else:
                subprocess.run([str(cli), "--state-dir", str(state), "dispatch", "worker-commit", "enable",
                                "--root", str(root), "--branch", "worker"], env=env, check=True, stdout=subprocess.DEVNULL)
                cmd = [str(cli), "--state-dir", str(state), "dispatch", "run", "--once", "--json",
                       "--queue", str(queue), "--host", "codex", "--model", "gpt-5.4"]
            test = pool.submit(subprocess.run, cmd, cwd=root, env=env, capture_output=True, timeout=180)
            try:
                for _ in range(120):
                    if primary.applied.wait(0.5):
                        break
                    if test.done():
                        result = test.result()
                        raise AssertionError(result.stderr.decode(errors="replace")[-2048:])
                else:
                    raise TimeoutError("worker did not apply its edit")
                run(root, base / "peer-profile", peer, "untouched peer target", "hello from peer")
                if revoked:
                    subprocess.run([str(cli),"--state-dir",str(state),"dispatch","worker-commit","disable","--root",str(root),"--branch","worker"],env=env,check=True,stdout=subprocess.DEVNULL)
            finally:
                primary.finish.set()
            result = test.result()
            if result.returncode:
                raise AssertionError(result.stderr.decode(errors="replace")[-2048:])
        response = json.loads((root / "fixture-response").read_text())
        assert response["wrong_token"] == "refused"
        assert (root / "fixture-denials").read_text() == "True,True,True"
        assert (root / "fixture-peer-socket").read_text() == "True", "worker could reach a different job socket"
        with cli.open("rb") as executable:
            cli_digest = hashlib.file_digest(executable, "sha256").hexdigest()
        findings = {
            "scenario": "revoked" if revoked else "accepted",
            "entry_point": "launcher" if unit else "dispatch run --once",
            "host": subprocess.check_output([host, "--version"], text=True).strip(),
            "cli_sha256": cli_digest,
            "neighbor_unix_socket_denied": True,
            "model": "deterministic loopback responses",
            "native_workers": 2,
            "wrong_token": response["wrong_token"],
            "worker_request": response["status"],
            "repeated_request": response["retry_status"],
            "git_directory_write_denied": True,
            "common_git_directory_write_denied": True,
            "coordinator_state_write_denied": True,
        }
        if not unit:
            record, = json.loads(result.stdout)["started"]
            output = Path(record["log"]).read_text()
            assert "Done." in output, "native handoff missing from dispatch log"
            assert "fixture request completed" in output, "native tool result missing from dispatch log"
            findings["native_handoff_and_command_output_recorded"] = True
        if revoked:
            assert response["status"] == response["retry_status"] == "refused"
            assert response["commit"] is None and response["retry_commit"] is None
            assert git(root,"rev-parse","HEAD").strip() == head
            if not unit:
                record, = json.loads(result.stdout)["started"]
                assert not record.get("commits")
            assert git(remote, "show-ref") == remote_refs
            findings.update(commit_count=0, remote_refs_changed=False)
            print("PASS: owner revocation during the native turn prevented its commit.")
            return findings
        assert response["status"] == response["retry_status"] == "committed" and response["same_replay"]
        assert response["commit"] == git(root,"rev-parse","HEAD").strip()
        if not unit:
            record, = json.loads(result.stdout)["started"]
            assert record["commits"] == [response["commit"]]
            assert record["session_id"].startswith("codex.")
        assert git(root, "rev-parse", "HEAD^").strip() == head
        assert git(root, "show", "HEAD:worker.txt") == ORIGINAL.replace("old worker line", "hello from worker")
        assert (root / "worker.txt").read_text() == with_staged_peer(AFTER).replace("untouched peer target", "hello from peer")
        assert git(root, "show", ":worker.txt") == with_staged_peer(ORIGINAL).replace("old worker line", "hello from worker")
        assert git(root, "show", ":peer-staged.txt") == "staged by peer\n"
        assert git(remote, "show-ref") == remote_refs
        findings.update(commit_count=1, replay_returned_same_sha=True, remote_refs_changed=False,
                        staged_peer_hunk_preserved=True, staged_peer_file_preserved=True,
                        concurrent_peer_hunk_preserved=True, owner_hunk_preserved=True)
        print("PASS: the verified worker commit preserved peer and owner edits, staging and remote refs.")
        return findings
    finally:
        peer_listener.close()
        daemon.terminate()
        daemon.wait(timeout=10)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", type=Path, required=True, help="candidate langspan binary")
    parser.add_argument("--unit", type=Path, help="exercise the launcher directly using a candidate lib test binary")
    parser.add_argument("--revoked", action="store_true", help="revoke the grant during the native turn")
    parser.add_argument("--evidence", type=Path, help="write a privacy-safe JSON summary after all checks pass")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=Path.home()) as tmp, ThreadingHTTPServer(
        ("127.0.0.1", 0), CommitModel
    ) as primary, ThreadingHTTPServer(("127.0.0.1", 0), Model) as peer:
        findings = check(Path(tmp).resolve(), primary, peer, args.cli.resolve(), args.unit.resolve() if args.unit else None, args.revoked)
        if args.evidence:
            args.evidence.write_text(json.dumps(findings,indent=2,sort_keys=True)+"\n")
