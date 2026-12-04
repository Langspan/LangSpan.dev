"""One native CLI phase with bounded tool events, duration and cost."""
import json
import math
import os
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import time

import native_sandbox as sandbox

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"outcomes"))
import hosts


def phase_usage(host, log):
    """Return complete provider-reported usage and whether the host submitted."""
    if host == "claude":
        sessions = {e.get("session_id") for e in log}
        results = [e for e in log if e.get("type") == "result"]
        if len(sessions) != 1 or None in sessions or len(results) != 1 or results[0] is not log[-1]:
            return None, None, False
        result = results[0]
        keys = ("input_tokens","output_tokens","cache_read_input_tokens","cache_creation_input_tokens")
        usage = result.get("usage") or {}
        tokens = sum(usage[k] for k in keys) if all(
            type(usage.get(k)) is int and usage[k] >= 0 for k in keys) else None
        cost = result.get("total_cost_usd")
        if type(cost) not in (int, float) or not math.isfinite(cost) or cost < 0:
            cost = None
        return tokens, cost, result.get("subtype") == "success" and result.get("is_error") is False
    totals = []
    for e in log:
        if e.get("type") == "turn.completed":
            u = e.get("usage") or {}
            if all(type(u.get(k)) is int and u[k] >= 0 for k in ("input_tokens","output_tokens")):
                totals.append(u["input_tokens"] + u["output_tokens"])
    return sum(totals) if totals else None, None, bool(totals)


def invoke(host, work, tmp, config, prompt, seconds, tool_limit, budget=.5, *, max_turns=None, observe=None):
    environment = sandbox.shell_env(work, tmp)
    if host == "codex":
        environment["CODEX_HOME"] = str(config)
        argv = [str(hosts.executable(host)), "exec", "--json", "--ephemeral", "--skip-git-repo-check",
                "--ignore-user-config", "--ignore-rules", *sandbox.options(work,tmp),
                "-c", 'approval_policy="never"', "-c", 'web_search="disabled"',
                "-c", 'model_reasoning_effort="low"', "-c", 'shell_environment_policy.inherit="all"',
                "-m", "gpt-6.2-sol"]
        for feature in ("hooks","apps","plugins","multi_agent","skill_search","memories"):
            argv += ["--disable", feature]
        argv += ["-"]
    else:
        wrapper = sandbox.prefix(config, work, tmp)
        environment.update(HOME=str(Path.home()), USER=os.environ["USER"], CLAUDE_CODE_SHELL_PREFIX=str(wrapper),
                           CLAUDE_CODE_SUBPROCESS_ENV_SCRUB="1", CLAUDE_CODE_SKIP_PROMPT_HISTORY="1")
        argv = [str(hosts.executable(host)), "-p", "--safe-mode", "--setting-sources", "",
                "--tools", "Bash", "--allowedTools", "Bash", "--strict-mcp-config",
                "--permission-mode", "dontAsk", "--disable-slash-commands", "--no-session-persistence",
                "--output-format", "stream-json", "--verbose", "--model", "sonnet",
                "--max-budget-usd", str(budget)]
    if max_turns is not None:
        if host != "claude":
            raise ValueError("native turn limit is only calibrated for Claude")
        argv += ["--max-turns", str(max_turns)]
    start = time.monotonic()
    log = []
    failure = None
    tool_ids = set()
    proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            cwd=work, env=environment, start_new_session=True)
    proc.stdin.write(prompt.encode()); proc.stdin.close()
    buffer = bytearray()
    with selectors.DefaultSelector() as selector:
        selector.register(proc.stdout, selectors.EVENT_READ)
        try:
            while True:
                left = seconds - (time.monotonic() - start)
                if left <= 0 or not selector.select(left):
                    failure = "time_limit"
                    break
                chunk = os.read(proc.stdout.fileno(), 65536)
                if not chunk:
                    if buffer.strip():
                        failure = "unterminated_host_event"
                    break
                buffer.extend(chunk)
                if len(buffer) > 2500000:
                    failure = "output_limit"
                    break
                while b"\n" in buffer:
                    line, _, tail = buffer.partition(b"\n")
                    buffer = bytearray(tail)
                    try:
                        event = json.loads(line)
                    except ValueError:
                        failure = "malformed_host_event"
                        break
                    if not isinstance(event, dict):
                        failure = "malformed_host_event"
                        break
                    log.append(event)
                    if host == "codex" and event.get("type") == "item.started":
                        item = event.get("item", {})
                        if item.get("type") in ("command_execution","file_change"):
                            tool_ids.add(item.get("id"))
                    if host == "claude" and event.get("type") == "assistant":
                        tool_ids.update(x.get("id") for x in event.get("message",{}).get("content",[])
                                        if x.get("type") == "tool_use")
                    if observe:
                        failure = observe(event)
                    if not failure and len(tool_ids) >= tool_limit:
                        failure = "tool_limit"
                    if failure:
                        break
                if failure:
                    break
        finally:
            stop = failure is not None or sys.exc_info()[0] is not None
            if not stop:
                try:
                    proc.wait(timeout=max(0, seconds - (time.monotonic() - start)))
                except subprocess.TimeoutExpired:
                    failure = "time_limit"
                    stop = True
            if stop:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.wait(timeout=15)
            proc.stdout.close()
    tokens, cost, successful = phase_usage(host, log)
    if failure in ("delegation", "unexpected_session", "event_after_terminal_result"):
        tokens = cost = None
    return dict(tools=len(tool_ids),elapsed_s=round(time.monotonic()-start,2),
                failure=failure or (None if successful and proc.returncode == 0 else "provider_or_incomplete"),
                tokens=tokens,usd=cost), log
