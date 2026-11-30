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

A LangSpan-arm session (issue #924) also runs the hooks the driver wrote,
and nothing else. Codex loads the sign-in folder's `hooks.json` even with
`--ignore-user-config`, but its trust record is in the `config.toml` that
option leaves out, so those hooks stay untrusted and never run. The command
line trusts the session's project and exactly the hooks in the driver's
HOOKS file, by the hash Codex computes for each (`trust`); a hook changed
after that no longer matches and does not run. The flag
`--dangerously-bypass-hook-trust` is never used: it runs the sign-in
folder's hooks, and not the project's. LangSpan's skill text is the
session's developer instructions, and its `langspan` commands reach the
run's coordinator through its socket, the one network endpoint the profile
allows. Codex's managed proxy enforces that, with no domain allowed;
without it, a network section opens the whole network.
"""

import hashlib
import json
import os
from pathlib import Path
import re
import shlex

HOME_ENV = "LANGSPAN_BENCH_CODEX_HOME"
BIN_ENV = "LANGSPAN_BENCH_CODEX"
PROFILE = "benchmark"
# Where `langspan hooks install codex` writes a checkout's hooks.
HOOKS = Path(".codex", "hooks.json")
# What a session may produce. Anything else, an MCP call or a web search
# say, stops it.
ITEMS = ("agent_message", "reasoning", "command_execution", "file_change", "todo_list", "error")
FORBIDDEN_FLAGS = ("--dangerously-bypass-approvals-and-sandbox", "--dangerously-bypass-hook-trust",
                   "--approve-for-me", "--add-dir", "--trust", "--full-auto")


def argv(executable, prompt, checkout, denied=(), writable=(), model=None, skill=None, hooks=None, socket=None):
    """The exact Codex command line for one session working in CHECKOUT.
    With SKILL, LangSpan's skill text, it is a LangSpan-arm session: it runs
    the hooks in the file HOOKS and may reach the coordinator's SOCKET.
    HOOKS is the checkout's own, or for a linked worktree its main
    checkout's, the only project hooks Codex runs there."""
    checkout = Path(checkout)
    paths = {":root": "read", str(checkout): "write", str(checkout / ".git"): "write",
             **{str(path): "write" for path in writable}, **{str(path): "deny" for path in denied}}
    filesystem = ", ".join("%s = %s" % (json.dumps(path), json.dumps(mode)) for path, mode in paths.items())
    command = [executable, "exec", "--json", "--ephemeral", "--ignore-user-config", "--ignore-rules",
               "--disable", "memories", "-c", 'approval_policy="never"',
               "-c", 'web_search="disabled"', "-c", 'default_permissions="%s"' % PROFILE,
               "-c", "permissions.%s.filesystem={%s}" % (PROFILE, filesystem), "-C", str(checkout)]
    if skill is None:
        command += ["--disable", "hooks"]
    else:
        # Codex keys trust to resolved paths, as `hooks install` prints.
        hooks = Path(os.path.realpath(hooks))
        projects = {os.path.realpath(checkout), str(hooks.parent.parent)}
        network = ('enabled=true, mode="limited", domains={}, allow_local_binding=false, unix_sockets={%s="allow"}'
                   % json.dumps(os.path.realpath(socket)))
        command += ["--enable", "network_proxy", "-c", "permissions.%s.network={%s}" % (PROFILE, network),
                    "-c", "projects={%s}" % ", ".join('%s={trust_level="trusted"}' % json.dumps(root)
                                                      for root in sorted(projects)),
                    "-c", trust(hooks), "-c", "developer_instructions=" + json.dumps(skill, ensure_ascii=False)]
    if model:
        command += ["--model", model]
    command += ["--", prompt]
    assert not set(command) & set(FORBIDDEN_FLAGS)
    return command


def trust(hooks):
    """The `-c` setting that trusts each hook in the file HOOKS, under the
    key and hash Codex 0.172 gives it (`hook_hash` in codex-rs/hooks/src/
    engine/discovery.rs): the SHA-256 of its event, matcher and handler as
    sorted, compact UTF-8 JSON. Only a hook as written then is trusted."""
    entries = []
    for event, groups in json.loads(hooks.read_text(encoding="utf-8"))["hooks"].items():
        name = re.sub(r"(?<!^)(?=[A-Z])", "_", event).lower()
        for group_index, group in enumerate(groups):
            for hook_index, hook in enumerate(group["hooks"]):
                handler = {"type": hook["type"], "command": hook["command"], "timeout": hook["timeout"],
                           "async": hook.get("async", False)}
                identity = {"event_name": name, "hooks": [handler],
                            **({"matcher": group["matcher"]} if "matcher" in group else {})}
                text = json.dumps(identity, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
                digest = hashlib.sha256(text.encode()).hexdigest()
                key = "%s:%s:%d:%d" % (hooks, name, group_index, hook_index)
                entries.append('%s={trusted_hash="sha256:%s"}' % (json.dumps(key), digest))
    return "hooks.state={%s}" % ", ".join(entries)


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
        if kind == "thread.started":
            # The thread is the session LangSpan's hooks name `codex.<id>`.
            found.append({"type": "system", "subtype": "init", "session_id": event.get("thread_id")})
        elif item.get("type") == "agent_message":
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
