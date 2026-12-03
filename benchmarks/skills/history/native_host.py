"""One native CLI phase with bounded tool events, duration and cost."""
import json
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


def invoke(host, work, tmp, config, prompt, seconds, tool_limit, budget=.5):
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
    start = time.monotonic()
    log = []
    failure = None
    tools = 0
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
                        continue
                    log.append(event)
                    if host == "codex" and event.get("type") == "item.started":
                        tools += (event.get("item",{}).get("type") in ("command_execution","file_change"))
                    if host == "claude" and event.get("type") == "assistant":
                        tools += sum(x.get("type")=="tool_use" for x in event.get("message",{}).get("content",[]))
                if tools >= tool_limit:
                    failure = "tool_limit"
                    break
        finally:
            if failure and proc.poll() is None:
                os.killpg(proc.pid,signal.SIGKILL)
            proc.wait(timeout=15)
            proc.stdout.close()
    token_list, cost = [], None
    successful = False
    for e in log:
        if e.get("type") == "turn.completed":
            usage=e.get("usage",{})
            if all(isinstance(usage.get(k),int) for k in ("input_tokens","output_tokens")):
                token_list.append(usage["input_tokens"] + usage["output_tokens"])
                successful=True
        if e.get("type") == "result":
            usage=e.get("usage",{})
            keys=("input_tokens","output_tokens","cache_read_input_tokens","cache_creation_input_tokens")
            if all(isinstance(usage.get(k),int) for k in keys):
                token_list.append(sum(usage[k] for k in keys))
            cost=e.get("total_cost_usd")
            successful=e.get("subtype")=="success" and not e.get("is_error")
    return dict(tools=tools,elapsed_s=round(time.monotonic()-start,2),
                failure=failure or (None if successful and proc.returncode == 0 else "provider_or_incomplete"),
                tokens=sum(token_list) if token_list else None,usd=cost), log
