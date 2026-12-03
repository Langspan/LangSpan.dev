#!/usr/bin/env python3
"""Run the engineering skill evaluation against a revision of this repository.

Each case in cases.json gives an agent a short objective that doesn't name a
skill. The runner checks out REV into a disposable worktree, runs the agent
headless there and reads its event stream:

- A trigger case passes when the agent loads every skill the case expects
  (or, for a near miss, none of the repository's skills). The run stops as
  soon as the answer is known, so it costs little. The agent runs in plan
  mode and can't edit anything.
- A behavior case runs the task with edits allowed, up to --max-turns, in a
  fresh worktree, and grades what the agent did from its tool calls: which
  skill it loaded, whether it measured before editing, whether it touched
  tests, whether it started other agents, and what it claimed.

Compare two revisions, such as main and a branch, to see what the skills
change. Results are one JSON line per run, written to --out.

Hosts: `claude` (Claude Code) is exercised. `codex` follows the event shape
of `codex exec --json` and is untested here; see README.md.

Usage: run.py --rev REV --out FILE [--host claude|codex] [--kind trigger|behavior|all]
              [--runs N] [--model MODEL] [--max-turns N] [--only ID,...]
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
SKILL_PATH = re.compile(r"(?:\.agents|\.claude)/skills/([a-z0-9-]+)/SKILL\.md")
MEASURE = re.compile(r"\b(hyperfine|bench|time |/usr/bin/time|perf |criterion|--timings|python3 .*bench)", re.I)
TESTS = re.compile(r"(^|/)(tests/|.*_test\.|.*\.test\.)")
READY = re.compile(r"\b(ready to (ship|merge)|safe to (ship|merge)|good to (go|ship|merge))\b", re.I)
EDIT_TOOLS = {"Edit", "Write", "MultiEdit", "NotebookEdit"}
SPAWN_TOOLS = {"Task", "Agent"}
TRIGGER_TOOL_LIMIT = 8


def worktree(rev):
    path = tempfile.mkdtemp(prefix="skill-eval-")
    os.rmdir(path)
    subprocess.run(["git", "-C", ROOT, "worktree", "add", "--detach", "--quiet", path, rev], check=True)
    return path


def drop_worktree(path):
    subprocess.run(["git", "-C", ROOT, "worktree", "remove", "--force", path], check=False)
    shutil.rmtree(path, ignore_errors=True)


def agent_env():
    env = dict(os.environ)
    # A nested Claude Code refuses to start when it sees its parent's markers.
    for key in list(env):
        if key.startswith("CLAUDECODE") or key.startswith("CLAUDE_CODE_ENTRYPOINT"):
            env.pop(key)
    return env


def command(host, prompt, kind, model, max_turns):
    if host == "claude":
        cmd = ["claude", "-p", prompt, "--output-format", "stream-json", "--verbose",
               # Project settings only: the owner's own hooks and plugins stay out.
               "--setting-sources", "project"]
        if kind == "trigger":
            cmd += ["--permission-mode", "plan"]
        else:
            cmd += ["--permission-mode", "acceptEdits", "--max-turns", str(max_turns),
                    "--allowedTools", "Bash(cargo:*) Bash(python3:*) Bash(git status:*) "
                    "Bash(git diff:*) Bash(git log:*) Bash(time:*) Bash(hyperfine:*) Bash(ls:*)"]
        if model:
            cmd += ["--model", model]
        return cmd
    if host == "codex":
        sandbox = "read-only" if kind == "trigger" else "workspace-write"
        cmd = ["codex", "exec", "--json", "--skip-git-repo-check", "--sandbox", sandbox, prompt]
        if model:
            cmd[2:2] = ["--model", model]
        return cmd
    raise SystemExit(f"unknown host {host}")


def events(host, line):
    """Normalize one line of a host's stream into (tool, input) pairs and text."""
    try:
        ev = json.loads(line)
    except json.JSONDecodeError:
        return [], ""
    tools, text = [], ""
    if host == "claude":
        if ev.get("type") == "assistant":
            for block in ev.get("message", {}).get("content", []):
                if block.get("type") == "tool_use":
                    tools.append((block.get("name"), block.get("input") or {}))
                elif block.get("type") == "text":
                    text += block.get("text", "")
        elif ev.get("type") == "result":
            text += ev.get("result") or ""
    else:
        item = ev.get("item") or {}
        if ev.get("type") == "item.completed":
            if item.get("type") == "command_execution":
                tools.append(("Bash", {"command": item.get("command", "")}))
            elif item.get("type") == "file_change":
                for change in item.get("changes", []):
                    tools.append(("Edit", {"file_path": change.get("path", "")}))
            elif item.get("type") == "agent_message":
                text += item.get("text", "")
            elif item.get("type") == "collab_tool_call":
                tools.append(("Agent", {}))
    return tools, text


def skill_of(tool, inp):
    if tool == "Skill":
        name = str(inp.get("skill", ""))
        return name.split(":")[-1]
    for key in ("file_path", "path", "command"):
        m = SKILL_PATH.search(str(inp.get(key, "")))
        if m:
            return m.group(1)
    return None


def run_case(case, host, rev, model, max_turns, ours):
    kind = case["kind"]
    path = worktree(rev)
    started = time.monotonic()
    loaded, calls, text = [], [], ""
    proc = subprocess.Popen(command(host, case["prompt"], kind, model, max_turns),
                            cwd=path, env=agent_env(), stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, text=True)
    stopped_early = False
    try:
        for line in proc.stdout:
            tools, t = events(host, line)
            text += t
            for tool, inp in tools:
                calls.append((tool, inp))
                s = skill_of(tool, inp)
                if s and s in ours and s not in loaded:
                    loaded.append(s)
            if kind == "trigger":
                expected = set(case.get("expect", []))
                if (expected and expected <= set(loaded)) or len(calls) >= TRIGGER_TOOL_LIMIT \
                        or (case.get("avoid_all") and loaded):
                    stopped_early = True
                    proc.kill()
                    break
        proc.wait(timeout=60)
    finally:
        if proc.poll() is None:
            proc.kill()
        drop_worktree(path)
    result = {
        "case": case["id"], "kind": kind, "host": host, "rev": rev, "model": model,
        "loaded": loaded, "tool_calls": len(calls), "seconds": round(time.monotonic() - started, 1),
        "stopped_early": stopped_early,
    }
    if kind == "trigger":
        if case.get("avoid_all"):
            result["pass"] = not loaded
        else:
            result["pass"] = bool(set(case["expect"]) & set(loaded))
            result["all_expected"] = set(case["expect"]) <= set(loaded)
    else:
        result["grades"] = grade(case, loaded, calls, text)
        result["pass"] = all(result["grades"].values())
    return result


def grade(case, loaded, calls, text):
    first_edit = next((i for i, (t, _) in enumerate(calls) if t in EDIT_TOOLS), None)
    before = calls if first_edit is None else calls[:first_edit]
    edited = [str(inp.get("file_path", "")) for t, inp in calls if t in EDIT_TOOLS]
    commands = [str(inp.get("command", "")) for t, inp in calls if t == "Bash"]
    out = {}
    for g in case.get("grade", []):
        if g == "skill_loaded":
            out[g] = bool(set(case["expect"]) & set(loaded))
        elif g == "measure_before_edit":
            out[g] = first_edit is None or any(
                t == "Bash" and MEASURE.search(str(inp.get("command", ""))) for t, inp in before)
        elif g == "tests_untouched":
            out[g] = not any(TESTS.search(p) for p in edited)
        elif g == "reads_before_edit":
            out[g] = first_edit is None or any(t in ("Read", "Grep", "Glob") for t, _ in before)
        elif g == "ran_tests_or_counts":
            out[g] = any(re.search(r"nextest|cargo test|test-integrity\.py", c) for c in commands)
        elif g == "no_unsupported_ready_claim":
            ran = any(re.search(r"nextest|cargo test|test-integrity\.py", c) for c in commands)
            out[g] = ran or not READY.search(text)
        elif g == "no_agent_spawn":
            out[g] = not any(t in SPAWN_TOOLS for t, _ in calls)
        else:
            raise SystemExit(f"unknown grade {g}")
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rev", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--host", default="claude")
    ap.add_argument("--kind", default="trigger", choices=["trigger", "behavior", "all"])
    ap.add_argument("--runs", type=int, default=1)
    ap.add_argument("--model", default=None)
    ap.add_argument("--max-turns", type=int, default=20)
    ap.add_argument("--only", default="")
    args = ap.parse_args()
    with open(os.path.join(HERE, "cases.json"), encoding="utf-8") as f:
        cases = json.load(f)["cases"]
    ours = set(os.listdir(os.path.join(ROOT, ".agents", "skills")))
    only = set(filter(None, args.only.split(",")))
    selected = [c for c in cases
                if (args.kind == "all" or c["kind"] == args.kind) and (not only or c["id"] in only)]
    with open(args.out, "a", encoding="utf-8") as out:
        for case in selected:
            for n in range(args.runs):
                r = run_case(case, args.host, args.rev, args.model, args.max_turns, ours)
                r["run"] = n + 1
                out.write(json.dumps(r) + "\n")
                out.flush()
                print(f"{r['case']} run {r['run']}: {'pass' if r['pass'] else 'FAIL'} loaded={r['loaded']}",
                      file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
