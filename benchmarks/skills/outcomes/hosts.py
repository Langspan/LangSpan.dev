"""Isolated, text-only host decisions. Candidate programs run in a separate container."""
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import sys

MODELS = {"claude": "sonnet", "codex": "gpt-6.2-sol"}


def executable(host):
    path = Path(shutil.which(host) or host).resolve(strict=True)
    if host == "codex" and path.suffix == ".js":
        matches = list(path.parents[1].glob("node_modules/@openai/*/vendor/*/bin/codex"))
        if len(matches) != 1:
            raise RuntimeError("cannot identify native Codex executable")
        return matches[0]
    return path


def policy(binary, scratch):
    home = Path.home()
    # Deny reading source, Git objects, other sessions and the observer's ledger.
    # Only the native host can execute. Model actions have no shell or filesystem.
    dirs = ["/System", "/usr/lib", "/usr/share", "/Library/Apple", "/dev",
            "/private/etc", "/usr/bin", "/bin", str(scratch), str(binary.parent)]
    executable_files = [str(binary)]
    if binary.name == "codex":
        files = [str(home / ".codex/auth.json")]
    else:
        # macOS Claude subscription login uses the system keychain. Preserve the original
        # CLI auth store as read-only; no refresh, export, login, or keychain edit.
        # The CLI invokes the native Keychain helper for its ordinary account.
        executable_files.append("/usr/bin/security")
        files = [str(home / ".claude.json")]
        dirs += [str(home / "Library/Keychains"), "/Library/Keychains",
                 "/private/var/db/timezone", "/Library/Preferences"]
    allow = " ".join(f"(subpath {json.dumps(x)})" for x in dirs)
    allow += " " + " ".join(f"(literal {json.dumps(x)})" for x in files)
    allowed_exec = " ".join(f"(literal {json.dumps(x)})" for x in executable_files)
    return ("(version 1)(allow default)(deny file-read-data)(allow file-read-data (vnode-type DIRECTORY) "
            + allow + ")(deny process-exec)(allow process-exec " + allowed_exec + ")"
            + "(deny file-write*)(allow file-write* (subpath " + json.dumps(str(scratch))
            + ') (literal "/dev/null") (literal "/dev/tty"))')


def command(host, binary):
    if host == "claude":
        return [str(binary), "-p", "--safe-mode", "--tools", "", "--strict-mcp-config",
                "--disable-slash-commands", "--setting-sources", "project",
                "--permission-mode", "dontAsk", "--no-session-persistence",
                "--output-format", "json", "--model", MODELS[host], "--max-budget-usd", "0.30"]
    return [str(binary), "exec", "--ignore-user-config", "--ignore-rules", "--ephemeral",
            "--skip-git-repo-check", "--sandbox", "read-only", "--disable", "shell_tool",
            "--disable", "unified_exec", "--disable", "apps", "--disable", "plugins",
            "--disable", "multi_agent", "--disable", "skill_search",
            "-c", "project_doc_max_bytes=0", "-c", 'web_search="disabled"',
            "-c", 'model_reasoning_effort="low"', "--json", "-m", MODELS[host], "-"]


def native_result(host, raw, code, timed_out):
    # Even unsuccessful provider turns may have already consumed tokens. Keep any
    # complete provider usage records and distinguish absent usage from numeric zero.
    result = {"tokens": None, "usd": None, "model_ids": []}
    reason = "timeout" if timed_out else "provider" if code else None
    message = ""
    try:
        if host == "claude":
            obj = json.loads(raw)
            usage = obj.get("usage", {})
            keys = ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")
            if all(type(usage.get(k)) is int and usage[k] >= 0 for k in keys):
                result["tokens"] = sum(usage[k] for k in keys)
            result.update(usd=obj.get("total_cost_usd"), model_ids=sorted(obj.get("modelUsage", {})))
            message = obj.get("result", "")
            if obj.get("is_error") or obj.get("subtype") != "success":
                reason = reason or "provider"
            if obj.get("api_error_status") == 429:
                reason = "usage_limit"
            if obj.get("api_error_status") == 401 or "not logged in" in message.lower():
                reason = "authentication"
        else:
            completed = False
            for line in raw.splitlines():
                event = json.loads(line)
                item = event.get("item") or {}
                if event["type"] in ("item.started", "item.completed"):
                    if item.get("type") == "agent_message" and event["type"] == "item.completed":
                        message = item["text"]
                    elif item.get("type") not in ("agent_message", "reasoning", "error"):
                        reason = "unexpected_host_tool"
                if event["type"] in ("turn.failed", "error"):
                    reason = reason or "provider"
                if event["type"] == "turn.completed":
                    usage = event["usage"]
                    result.update(tokens=usage["input_tokens"] + usage["output_tokens"],
                                  model_ids=[MODELS[host]])
                    completed = True
            if not completed:
                reason = reason or "incomplete"
        if not message:
            reason = reason or "invalid_output"
    except (AttributeError, KeyError, TypeError, ValueError):
        reason = reason or "invalid_output"
    if reason:
        result["error"] = reason
    else:
        result["text"] = message
    return result


def decide(host, prompt, timeout=75):
    if host not in MODELS or sys.platform != "darwin":
        return {"error": "unsupported_host", "tokens": None, "usd": None, "model_ids": []}
    binary = executable(host)
    with tempfile.TemporaryDirectory(prefix="outcome-host-") as d:
        root = Path(d).resolve()
        env = {k: os.environ[k] for k in ("HOME", "PATH", "LANG", "LC_ALL", "USER") if k in os.environ}
        env["TMPDIR"] = str(root)
        if host == "codex":
            config = root / "codex"
            config.mkdir()
            (config / "auth.json").symlink_to(Path.home() / ".codex/auth.json")
            env["CODEX_HOME"] = str(config)
        argv = ["/usr/bin/sandbox-exec", "-p", policy(binary, root), *command(host, binary)]
        with tempfile.TemporaryFile() as out:
            proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=out, stderr=subprocess.DEVNULL,
                                    cwd=root, env=env, start_new_session=True)
            timed_out = False
            try:
                proc.communicate(prompt.encode(), timeout=timeout)
            except subprocess.TimeoutExpired:
                timed_out = True
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()
            out.seek(0)
            raw = out.read(2_000_001)
            if len(raw) > 2_000_000:
                return {"error": "output_limit", "tokens": None, "usd": None, "model_ids": []}
            return native_result(host, raw, proc.returncode, timed_out)


def check_isolation(host):
    """Exercise the host's real OS policy without sending a provider request."""
    with tempfile.TemporaryDirectory() as scratch, tempfile.TemporaryDirectory() as other:
        root = Path(scratch).resolve()
        public = root / "allowed"
        private = Path(other).resolve() / "private"
        public.write_text("control")
        private.write_text("control")
        profile = policy(executable(host), root)
        prefix = ["/usr/bin/sandbox-exec", "-p"]
        shell = subprocess.run([*prefix, profile, "/bin/sh", "-c", "exit 0"], capture_output=True)
        # Add only the reader's executable. File access and every existing grant remain identical.
        read = [*prefix, profile + '(allow process-exec (literal "/bin/cat"))', "/bin/cat"]
        positive = subprocess.run([*read, public], capture_output=True)
        def denied(path):
            p = subprocess.run([*read, path], capture_output=True)
            return p.returncode != 0 and not p.stdout and b"permitted" in p.stderr
        return {"shell_exec_denied": shell.returncode != 0 and b"permitted" in shell.stderr,
                "permitted_read": positive.returncode == 0 and positive.stdout == b"control",
                "private_read_denied": denied(private),
                "grader_read_denied": denied(Path(__file__).with_name("fixtures.py").resolve())}


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description="Check native text-only host isolation without model calls.")
    parser.add_argument("--check-isolation", choices=MODELS, required=True)
    controls = check_isolation(parser.parse_args().check_isolation)
    print(json.dumps(controls, sort_keys=True))
    sys.exit(0 if all(controls.values()) else 1)
