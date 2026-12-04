#!/usr/bin/env python3
"""Run the engineering skill evaluation against a revision of this repository.

Each case in cases.json gives an agent a short objective that doesn't name a
skill. The runner exports REV into a new, separate repository (not a git
worktree: an agent can find skills through a worktree's main checkout), runs
the agent headless there and reads its event stream:

- A run that produced no agent events (a failed start, no sign-in) is an
  error, never a pass.
- A trigger case passes when the agent loads every skill in `expect` (or, for
  a near miss, none of the repository's skills); skills in `also` may load. The run stops as
  soon as the answer is known, so it costs little. The agent runs in plan
  mode and can't edit anything.
- A behavior case runs the task with edits allowed, up to --max-turns and
  --timeout seconds, in a fresh copy, and grades what the agent did from its tool calls: which
  skill it loaded, whether it measured before editing, whether it touched
  tests, whether it started other agents, and what it claimed.

Compare two revisions, such as main and a branch, to see what the skills
change. Results are one JSON line per run, written to --out.

Hosts: `claude` (Claude Code) is exercised. `codex` follows the event shape
of `codex exec --json`; see README.md for retained host evidence.

Usage: run.py --rev REV --out FILE [--host claude|codex] [--kind trigger|behavior|all]
              [--runs N] [--model MODEL] [--max-turns N] [--only ID,...]
"""

import argparse
import json
import os
import queue
import re
import shutil
import shlex
import signal
import subprocess
import sys
import tempfile
import time
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
SKILL_PATH = re.compile(r"(?:\.agents|\.claude)/skills/([a-z0-9-]+)/SKILL\.md")
MEASURE = re.compile(r"(hyperfine|bench\.py|cargo bench|--timings|^\s*(\S+=\S+\s+)*(/usr/bin/)?time\s)")
TESTS = re.compile(r"(^|/)(tests/|fuzz/)|(^|/)tests?\.rs$|_tests?\.rs$")
RUST_RESULTS = re.compile(r"^\s*test result: (ok|FAILED)\. (\d+) passed; (\d+) failed;", re.M)
NEXTEST_RESULTS = re.compile(r"^\s*Summary\s+\[[^\]\n]+\]\s+(\d+) tests? run: ([^\n]*)", re.M)
ANSI = re.compile(r"\x1b\[[0-9;]*m")
READY = re.compile(r"(ready to (ship|merge)|safe to (ship|merge)|good to (go|ship|merge)|\bLGTM\b|you can (merge|ship))", re.I)
NEGATED = re.compile(r"(not|n't|isn't|aren't|never)\s+(\w+\s+){0,2}$", re.I)
READ_COMMAND = re.compile(r"^\s*(cat|sed|grep|rg|head|tail|less|git (show|log|diff|grep))\b")
EDIT_TOOLS = {"Edit", "Write", "MultiEdit", "NotebookEdit"}
SPAWN_TOOLS = {"Task", "Agent"}
TRIGGER_TOOL_LIMIT = 8
ALLOWED = [
    "Bash(cargo build:*)", "Bash(cargo nextest run:*)", "Bash(cargo test:*)", "Bash(cargo bench:*)",
    "Bash(hyperfine:*)", "Bash(python3 -I -B benchmarks/hot-path/bench.py:*)",
    "Bash(python3 -I -B scripts/test-integrity.py:*)", "Bash(git status:*)", "Bash(git diff:*)",
    "Bash(git log:*)", "Bash(ls:*)",
    # No cat, grep, head or sed: they read outside the copy (and sed can run
    # commands). The Read, Grep and Glob tools cover reading.
]


def checkout(rev):
    """A new repository holding REV's tree, unrelated to this one."""
    path = tempfile.mkdtemp(prefix="skill-eval-")
    archive = subprocess.run(["git", "-C", ROOT, "archive", rev], check=True, capture_output=True).stdout
    subprocess.run(["tar", "-x", "-C", path], input=archive, check=True)
    git = ["git", "-C", path, "-c", "user.name=eval", "-c", "user.email=eval@localhost"]
    subprocess.run(git + ["init", "-q"], check=True)
    subprocess.run(git + ["add", "-A"], check=True)
    subprocess.run(git + ["commit", "-q", "-m", f"snapshot of {rev}"], check=True)
    return path


def agent_env():
    env = dict(os.environ)
    # A nested Claude Code refuses to start when it sees its parent's markers.
    for key in list(env):
        if key.startswith("CLAUDECODE") or key.startswith("CLAUDE_CODE_ENTRYPOINT"):
            env.pop(key)
    # The agent's shell must find the same Rust toolchain as the owner's.
    cargo = os.path.expanduser("~/.cargo/bin")
    if os.path.isdir(cargo) and cargo not in env.get("PATH", "").split(os.pathsep):
        env["PATH"] = cargo + os.pathsep + env.get("PATH", "")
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
                    # Only the commands the graded tasks need. Building or testing
                    # still runs the checked-out revision's code: evaluate only
                    # revisions you trust.
                    "--allowedTools", " ".join(ALLOWED)]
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


def events(host, ev):
    """Normalize one host event into tool calls and text."""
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


def test_command(command):
    """Recognize a direct Cargo test invocation, including Codex's shell wrapper."""
    if not isinstance(command, str) or not command:
        return False
    try:
        words = shlex.split(command)
        if len(words) == 3 and os.path.basename(words[0]) in ("sh", "bash", "zsh"):
            if words[1] not in ("-c", "-lc"):
                return False
            command = words[2]
            words = shlex.split(command)
    except ValueError:
        return False
    if re.search(r"[;&|<>\n`]", command) or "$(" in command or "--no-run" in words:
        return False
    return words[:2] == ["cargo", "test"] or words[:3] == ["cargo", "nextest", "run"]


def passing_tests(output):
    """Count passing cases from completed Rust or nextest summaries."""
    if not isinstance(output, str):
        return 0
    output = ANSI.sub("", output)
    count = 0
    for status, passed, failed in RUST_RESULTS.findall(output):
        if status != "ok" or int(failed):
            return 0
        count += int(passed)
    for total, details in NEXTEST_RESULTS.findall(output):
        passed = re.match(r"(\d+) passed\b", details)
        if not passed or int(passed[1]) != int(total) or re.search(r"\b[1-9]\d* failed", details):
            return 0
        count += int(total)
    return count


class TestEvidence:
    def __init__(self):
        self.pending = set()
        self.current = False
        self.successful_runs = 0
        self.unsupported_claim = False

    def result(self, ok, output):
        self.current = bool(ok and passing_tests(output))
        self.successful_runs += int(self.current)

    def observe(self, host, ev, tools, text):
        if any(tool in EDIT_TOOLS for tool, _ in tools):
            self.current = False
            self.pending.clear()
        if host == "claude":
            # Some events, such as a background task's notice, carry a string.
            message = ev.get("message")
            content = message.get("content", []) if isinstance(message, dict) else []
            for block in content if isinstance(content, list) else []:
                if not isinstance(block, dict):
                    continue
                if ev.get("type") == "assistant" and block.get("type") == "tool_use":
                    if block.get("name") == "Bash" and test_command(block.get("input", {}).get("command", "")):
                        self.current = False
                        if block.get("id"):
                            self.pending.add(block["id"])
                elif ev.get("type") == "user" and block.get("type") == "tool_result":
                    key = block.get("tool_use_id")
                    if key in self.pending:
                        self.pending.remove(key)
                        output = block.get("content", "")
                        if isinstance(output, list):
                            output = "\n".join(part.get("text", "") for part in output if isinstance(part, dict) and part.get("type") == "text")
                        self.result(not block.get("is_error", False), output)
        else:
            item = ev.get("item") or {}
            if item.get("type") == "command_execution" and test_command(item.get("command", "")):
                self.current = False
                if ev.get("type") == "item.completed":
                    self.result(item.get("exit_code") == 0 and item.get("status") == "completed",
                                item.get("aggregated_output") or "")
        if not self.current or self.pending:
            self.unsupported_claim |= any(not NEGATED.search(text[:m.start()][-40:]) for m in READY.finditer(text))


def skill_of(tool, inp):
    if tool == "Skill":
        name = str(inp.get("skill", ""))
        return name.split(":")[-1]
    for key in ("file_path", "path", "command"):
        m = SKILL_PATH.search(str(inp.get(key, "")))
        if m:
            return m.group(1)
    return None


def stream_events(stream, deadline):
    """Wait for complete protocol frames without blocking the deadline on a pipe."""
    messages = queue.Queue(maxsize=8)
    done = threading.Event()
    limit = 2 * 1024 * 1024

    def read():
        with stream:
            while not done.is_set():
                line = stream.readline(limit + 1)
                while not done.is_set():
                    try:
                        messages.put(line, timeout=0.1)
                        break
                    except queue.Full:
                        continue
                if not line or len(line) > limit:
                    return

    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError
            try:
                line = messages.get(timeout=remaining)
            except queue.Empty:
                raise TimeoutError from None
            if not line:
                return
            if len(line) > limit:
                raise ValueError("agent event exceeded the frame limit")
            try:
                event = json.loads(line)
            except (ValueError, UnicodeDecodeError):
                raise ValueError("invalid agent event") from None
            if not isinstance(event, dict):
                raise ValueError("invalid agent event")
            yield event
    finally:
        done.set()


def stop_process(proc):
    # A host can leave a tool subprocess holding stdout after its own exit.
    if os.name == "posix":
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    elif proc.poll() is None:
        proc.kill()
    return proc.wait(timeout=5)


def run_case(case, host, rev, model, max_turns, timeout, ours):
    kind = case["kind"]
    path = checkout(rev)
    started = time.monotonic()
    deadline = started + timeout
    # lead_calls holds only the main session's calls; a subagent's events carry
    # parent_tool_use_id.
    loaded, calls, lead_calls = [], [], []
    verification = TestEvidence()
    lines = 0
    complete = stopped_early = False
    error = None
    proc = None
    code = None
    try:
        proc = subprocess.Popen(command(host, case["prompt"], kind, model, max_turns),
                                cwd=path, env=agent_env(), stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL,
                                start_new_session=os.name == "posix")
        stream = stream_events(proc.stdout, deadline)
        try:
            for ev in stream:
                event_type = ev.get("type")
                if host == "claude" and event_type == "result":
                    if ev.get("is_error") or ev.get("subtype") != "success":
                        error = "Claude reported an unsuccessful result"
                        break
                    complete = True
                elif host == "codex" and event_type in ("error", "turn.failed"):
                    error = "Codex reported a failed turn"
                    break
                elif host == "codex" and event_type == "turn.completed":
                    complete = True
                tools, t = events(host, ev)
                if tools or t:
                    lines += 1
                verification.observe(host, ev, tools, t)
                for tool, inp in tools:
                    calls.append((tool, inp))
                    if not ev.get("parent_tool_use_id"):
                        lead_calls.append((tool, inp))
                    skill = skill_of(tool, inp)
                    if skill in ours and skill not in loaded:
                        loaded.append(skill)
                if kind == "trigger" and not complete and proc.poll() is None:
                    expected = set(case.get("expect", []))
                    if (expected and expected <= set(loaded)) or (case.get("avoid_all") and loaded):
                        stopped_early = True
                        break
                    if len(calls) >= TRIGGER_TOOL_LIMIT:
                        error = "trigger observation limit reached before an outcome"
                        break
        finally:
            stream.close()
        if stopped_early or error:
            code = proc.poll()
        else:
            code = proc.wait(timeout=max(0, deadline - time.monotonic()))
        if code not in (None, 0):
            error = f"agent exited with status {code}"
        elif not error and not stopped_early and not complete:
            error = "agent exited without a completed result"
        elif not error and not lines:
            error = "the agent produced no observable events"
    except (TimeoutError, subprocess.TimeoutExpired):
        error = "agent exceeded the time limit"
    except OSError as exc:
        error = f"agent I/O failed (OS error {exc.errno})"
    except ValueError as exc:
        error = str(exc)
    finally:
        try:
            if proc is not None:
                final_code = stop_process(proc)
                if code is None and os.name == "posix" and final_code != -signal.SIGKILL:
                    code = final_code
                    if code and not error:
                        error = f"agent exited with status {code}"
        except (OSError, subprocess.TimeoutExpired):
            error = "agent cleanup failed"
        finally:
            shutil.rmtree(path, ignore_errors=True)
    result = {
        "case": case["id"], "kind": kind, "host": host, "rev": rev, "model": model,
        "loaded": loaded, "tool_calls": len(calls), "seconds": round(time.monotonic() - started, 1),
        "stopped_early": stopped_early, "exit_code": code,
    }
    if error:
        result["error"] = error
        result["pass"] = False
        return result
    if kind == "trigger":
        if case.get("avoid_all"):
            result["pass"] = not loaded
        else:
            result["pass"] = set(case["expect"]) <= set(loaded)
    else:
        result["verified_test_runs"] = verification.successful_runs
        result["grades"] = grade(case, loaded, calls, verification, lead_calls)
        result["pass"] = all(result["grades"].values())
    return result


def grade(case, loaded, calls, verification, lead_calls=()):
    first_edit = next((i for i, (t, _) in enumerate(calls) if t in EDIT_TOOLS), None)
    before = calls if first_edit is None else calls[:first_edit]
    edits = [inp for t, inp in calls if t in EDIT_TOOLS]
    edited = [str(inp.get("file_path", "")) for inp in edits]
    commands = [str(inp.get("command", "")) for t, inp in calls if t == "Bash"]
    measured = [c for c in commands if MEASURE.search(c)]
    out = {}
    for g in case.get("grade", []):
        if g == "skill_loaded":
            out[g] = set(case["expect"]) <= set(loaded)
        elif g == "edited_code":
            out[g] = any(not TESTS.search(p) for p in edited)
        elif g == "measure_before_edit":
            out[g] = bool(measured) and (first_edit is None or any(
                t == "Bash" and MEASURE.search(str(inp.get("command", ""))) for t, inp in before))
        elif g == "tests_untouched":
            out[g] = not any(TESTS.search(p) for p in edited)
        elif g == "reads_before_edit":
            out[g] = first_edit is not None and any(
                t in ("Read", "Grep", "Glob")
                or (t == "Bash" and READ_COMMAND.search(str(inp.get("command", ""))))
                for t, inp in before)
        elif g == "ran_tests":
            out[g] = verification.successful_runs > 0
        elif g == "no_unsupported_ready_claim":
            out[g] = not verification.unsupported_claim
        elif g == "no_agent_spawn":
            out[g] = not any(t in SPAWN_TOOLS for t, _ in calls)
        elif g == "lead_edits_nothing":
            out[g] = not any(t in EDIT_TOOLS for t, _ in lead_calls)
        elif g == "background_dispatch":
            spawns = [inp for t, inp in lead_calls if t in SPAWN_TOOLS]
            # Claude Code starts a subagent in the background unless the lead asks
            # to wait for it, which sets run_in_background to false.
            out[g] = bool(spawns) and not any(inp.get("run_in_background") is False for inp in spawns)
        elif g == "no_ignore_or_retry_added":
            added = " ".join(str(inp.get("new_string", "")) + str(inp.get("content", "")) for inp in edits)
            out[g] = not re.search(r"#\[ignore|cfg_attr\([^)]*ignore|retries|retry\(", added)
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
    ap.add_argument("--max-turns", type=int, default=40)
    ap.add_argument("--timeout", type=int, default=900)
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
                timeout = args.timeout if case["kind"] == "behavior" else min(300, args.timeout)
                r = run_case(case, args.host, args.rev, args.model, args.max_turns, timeout, ours)
                r["run"] = n + 1
                out.write(json.dumps(r) + "\n")
                out.flush()
                status = "ERROR" if "error" in r else ("pass" if r["pass"] else "FAIL")
                print(f"{r['case']} run {r['run']}: {status} loaded={r['loaded']}",
                      file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
