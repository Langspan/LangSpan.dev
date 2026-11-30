"""Codex as the benchmark's agent (issue #923): its command line, the item
kinds the tool guard lets a session produce, and its JSONL transcript read
as the stream-json the record reads from Claude Code.

A session runs `codex exec --json`. Nothing from the sign-in folder but the
sign-in loads: not its `config.toml`, its rules or its hooks, so a folder
also used for LangSpan dogfooding brings nothing into a session. Approvals
are `never`, so a call outside the permission profile fails and no prompt is
approved. The profile reads the whole disk but DENIED (other sessions'
checkouts, the run's other repositories) and writes only the session's
checkout and WRITABLE. Codex keeps a checkout's `.git` read-only unless it
is named, so it is named, or `git commit` would fail. Nothing else is
writable, the temporary folder included, so no folder carries anything from
one session to another, and network access stays off, as the profile names
none.
"""

import json
from pathlib import Path
import shlex

HOME_ENV = "LANGSPAN_BENCH_CODEX_HOME"
BIN_ENV = "LANGSPAN_BENCH_CODEX"
PROFILE = "benchmark"
# What a session may produce. Anything else, an MCP call or a web search
# say, stops it.
ITEMS = ("agent_message", "reasoning", "command_execution", "file_change", "todo_list", "error")
FORBIDDEN_FLAGS = ("--dangerously-bypass-approvals-and-sandbox", "--dangerously-bypass-hook-trust",
                   "--approve-for-me", "--add-dir", "--trust", "--full-auto")


def argv(executable, prompt, checkout, denied=(), writable=(), model=None):
    """The exact Codex command line for one session working in CHECKOUT."""
    checkout = Path(checkout)
    paths = {":root": "read", str(checkout): "write", str(checkout / ".git"): "write",
             **{str(path): "write" for path in writable}, **{str(path): "deny" for path in denied}}
    filesystem = ", ".join("%s = %s" % (json.dumps(path), json.dumps(mode)) for path, mode in paths.items())
    command = [executable, "exec", "--json", "--ephemeral", "--ignore-user-config", "--ignore-rules",
               "--disable", "hooks", "--disable", "memories", "-c", 'approval_policy="never"',
               "-c", 'web_search="disabled"', "-c", 'default_permissions="%s"' % PROFILE,
               "-c", "permissions.%s.filesystem={%s}" % (PROFILE, filesystem), "-C", str(checkout)]
    if model:
        command += ["--model", model]
    command += ["--", prompt]
    assert not set(command) & set(FORBIDDEN_FLAGS)
    return command


def unexpected(event):
    """The item kind EVENT starts or completes beyond ITEMS, as a list."""
    item = event.get("item") if event.get("type") in ("item.started", "item.completed") else None
    kind = item.get("type") if isinstance(item, dict) else None
    return [] if item is None or kind in ITEMS else ["item: %s" % kind]


def stream_json(events):
    """A Codex transcript's EVENTS as the stream-json events the record
    reads from Claude Code: each finished command a Bash call and its
    result, and each turn a result line, with its usage in Claude Code's
    token names and, on the last, the transcript's last agent message, which
    Codex may send after the turn ends. Codex reports no turn count,
    duration, cost or denials, so those stay unmeasured."""
    found, results, answer = [], [], None
    for event in events:
        kind, item = event.get("type"), event.get("item")
        item = item if kind == "item.completed" and isinstance(item, dict) else {}
        if item.get("type") == "agent_message":
            answer = item.get("text")
        elif item.get("type") == "command_execution":
            call = {"type": "tool_use", "id": item.get("id"), "name": "Bash",
                    "input": {"command": script(item.get("command"))}}
            result = {"type": "tool_result", "tool_use_id": item.get("id"), "content": item.get("aggregated_output"),
                      "is_error": item.get("exit_code") != 0}
            found += [{"type": "assistant", "message": {"content": [call]}},
                      {"type": "user", "message": {"content": [result]}}]
        elif kind in ("turn.completed", "turn.failed"):
            failed = kind == "turn.failed"
            results.append({"type": "result", "is_error": failed, "subtype": "error" if failed else "success",
                            "usage": usage(event.get("usage"))})
            found.append(results[-1])
    if results:
        results[-1]["result"] = answer
    return found


def script(command):
    """The script Codex's COMMAND, `SHELL -lc SCRIPT`, runs; COMMAND itself
    in any other form."""
    try:
        words = shlex.split(command) if isinstance(command, str) else []
    except ValueError:
        return command
    return words[2] if len(words) == 3 and words[1] in ("-c", "-lc") else command


def usage(reported):
    """Codex's USAGE in Claude Code's token names, or None when a count is
    missing or impossible. Codex's `input_tokens` is the whole input, cache
    reads and writes included; Claude Code's leaves both out."""
    if not isinstance(reported, dict):
        return None
    counts = [reported.get(key) for key in ("input_tokens", "cached_input_tokens", "cache_write_input_tokens",
                                            "output_tokens")]
    if not all(type(count) is int and count >= 0 for count in counts) or counts[1] + counts[2] > counts[0]:
        return None
    total, cached, written, output = counts
    return {"input_tokens": total - cached - written, "cache_read_input_tokens": cached,
            "cache_creation_input_tokens": written, "output_tokens": output}
