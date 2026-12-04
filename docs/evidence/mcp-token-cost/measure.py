"""Measure the input tokens a headless Claude Code session spends on LangSpan tasks.

Usage: WORK=DIR python3 -I measure.py OUT_DIR SKILL_MD REPS [CELL ...]
WORK is where each run's repository and state directory go; keep it short,
since a state directory path must fit a Unix socket name. LANGSPAN names the
binary (default: `langspan` on PATH, which setup.sh also uses).
A cell is TASK:ARM. Each run gets a fresh repository and coordinator (setup.sh),
one `claude -p` with stream-json output, and one row in OUT_DIR/runs.jsonl,
failed runs included. Raw streams go to OUT_DIR/raw/.
"""

import json
import os
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
LANGSPAN = os.environ.get("LANGSPAN", "langspan")
WHO = "Your LangSpan session ID is agent-a and the workspace ID is demo. "
PROMPTS = {
    "idle": "Reply with the single word OK.",
    "brief": WHO + "Use LangSpan to find out what other agent sessions in this repository are working on. Answer in one sentence. Do not edit any file.",
    "message": WHO + 'Use LangSpan to send session peer-b this message: "I am changing login() to await refresh()." Then reply DONE. Do not edit any file.',
    "check": WHO + "Before you would edit src/auth/session.ts, use LangSpan to check whether that write would be held right now, and by whom. Answer in one sentence. Do not edit any file.",
}
# arm -> (MCP server on, skill in the project, allowed tools, extra env)
ARMS = {
    "none": (False, False, "", {}),
    "skill": (False, True, "Skill", {}),
    "mcp": (True, False, "mcp__langspan", {}),
    "mcp_nosearch": (True, False, "mcp__langspan", {"ENABLE_TOOL_SEARCH": "false"}),
    "cli": (False, False, "Bash(langspan *)", {}),
    "cli_skill": (False, True, "Bash(langspan *),Skill", {}),
    "mcp_skill": (True, True, "mcp__langspan,Skill", {}),
}


def grade(task, run, result_text, state_events):
    text = (result_text or "").lower()
    if task == "idle":
        return "ok" in text
    if task == "brief":
        return "peer-b" in text and ("refresh" in text or "promise" in text)
    if task == "check":
        return "peer-b" in text and "held" in text and "not held" not in text
    if task == "message":
        return "await refresh()" in state_events
    return False


def one(out, skill_md, task, arm, rep):
    run_id = f"{task}-{arm}-{rep}"
    run = os.path.join(os.environ["WORK"], os.path.basename(out) + "-" + run_id)
    subprocess.run(["sh", os.path.join(HERE, "setup.sh"), run], check=True)
    repo = os.path.join(run, "repo")
    state = os.path.join(run, "state")
    mcp_on, skill_on, allowed, extra_env = ARMS[arm]
    if skill_on:
        d = os.path.join(repo, ".claude", "skills", "langspan")
        os.makedirs(d)
        with open(os.path.join(d, "SKILL.md"), "w") as f:
            f.write(skill_md)
    cfg = {"mcpServers": {}}
    if mcp_on:
        cfg["mcpServers"]["langspan"] = {"type": "stdio", "command": LANGSPAN, "args": ["mcp", "--state-dir", state]}
    cfg_path = os.path.join(run, "mcp.json")
    with open(cfg_path, "w") as f:
        json.dump(cfg, f)
    env = dict(os.environ, LANGSPAN_STATE_DIR=state, **extra_env)
    cmd = ["claude", "-p", PROMPTS[task], "--output-format", "stream-json", "--verbose",
           "--setting-sources", "project", "--strict-mcp-config", "--mcp-config", cfg_path,
           "--max-turns", "15"]
    if allowed:
        cmd += ["--allowedTools", allowed]
    start = time.monotonic()
    try:
        p = subprocess.run(cmd, cwd=repo, env=env, capture_output=True, text=True, timeout=600)
        stdout, exit_code = p.stdout, p.returncode
    except subprocess.TimeoutExpired as e:
        stdout, exit_code = (e.stdout or b"").decode() if isinstance(e.stdout, bytes) else (e.stdout or ""), "timeout"
    secs = round(time.monotonic() - start, 1)
    events = subprocess.run([LANGSPAN, "--state-dir", state, "events", "--json"],
                            capture_output=True, text=True).stdout if task == "message" else ""
    subprocess.run(["sh", os.path.join(HERE, "teardown.sh"), run])
    os.makedirs(os.path.join(out, "raw"), exist_ok=True)
    with open(os.path.join(out, "raw", run_id + ".jsonl"), "w") as f:
        f.write(stdout)
    calls, seen, tools, init, result = [], set(), [], {}, {}
    for line in stdout.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if m.get("type") == "system" and m.get("subtype") == "init":
            init = m
        elif m.get("type") == "assistant":
            msg = m["message"]
            if msg["id"] not in seen:
                seen.add(msg["id"])
                u = msg.get("usage", {})
                calls.append(u.get("input_tokens", 0) + u.get("cache_creation_input_tokens", 0) + u.get("cache_read_input_tokens", 0))
            for block in msg.get("content", []):
                if block.get("type") == "tool_use":
                    arg = json.dumps(block.get("input", {}))
                    tools.append(block["name"] + " " + arg.replace(run, "$RUN")[:200])
        elif m.get("type") == "result":
            result = m
    u = result.get("usage", {})
    row = {
        "run_id": run_id, "task": task, "arm": arm, "rep": rep,
        "exit": exit_code, "is_error": result.get("is_error"), "subtype": result.get("subtype"),
        "graded_ok": grade(task, run, result.get("result"), events) if result else False,
        "api_calls": len(calls),
        "input_tokens_total": u.get("input_tokens", 0) + u.get("cache_creation_input_tokens", 0) + u.get("cache_read_input_tokens", 0),
        "input_tokens_first_call": calls[0] if calls else None,
        "input_tokens_per_call": calls,
        "output_tokens": u.get("output_tokens"),
        "cost_usd": result.get("total_cost_usd"),
        "seconds": secs,
        "model": next(iter(result.get("modelUsage", {}) or {}), init.get("model")),
        "tools_loaded": len(init.get("tools", [])),
        "langspan_tools_loaded": sum(1 for t in init.get("tools", []) if t.startswith("mcp__langspan")),
        "skills": [s for s in init.get("skills", []) if "langspan" in str(s)],
        "tool_calls": tools,
        "answer": (result.get("result") or "")[:300].replace(run, "$RUN"),
    }
    with open(os.path.join(out, "runs.jsonl"), "a") as f:
        f.write(json.dumps(row) + "\n")
    print(run_id, row["graded_ok"], row["input_tokens_total"], row["api_calls"], flush=True)
    return row


def main():
    out, skill_path, reps = sys.argv[1], sys.argv[2], int(sys.argv[3])
    with open(skill_path) as f:
        skill_md = f.read()
    cells = [c.split(":") for c in sys.argv[4:]]
    jobs = [(t, a, r) for r in range(1, reps + 1) for t, a in cells]
    with ThreadPoolExecutor(max_workers=int(os.environ.get("PARALLEL", "3"))) as ex:
        list(ex.map(lambda j: one(out, skill_md, *j), jobs))


if __name__ == "__main__":
    main()
