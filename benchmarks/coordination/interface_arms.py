"""Interface-change comparison arms for the coordination benchmark (#966, part of #933).

Adds three comparison conditions alongside ``worktrees``, ``awareness_only`` and
``langspan``, keeping tools, isolation rules, combined tests and the single
repair attempt identical across arms:

- ``broadcast``: runs sessions concurrently on the same schedule and
  ``--stagger`` as ``worktrees`` and ``langspan``, observes the leader's real
  ``git diff`` as it works, builds one bounded single-line notice (old
  signature -> new signature, at most 240 UTF-8 bytes) and delivers only that
  line once to dependent sessions working in their own isolated clones.
- ``sequential``: hands off the committed repository state from one session to
  the next in order (leader first when the family has one), so each session
  starts from the previous session's tree.
- ``single_agent``: gives one session all task specifications (both specs at
  N = 2) in one combined prompt on a single clone.

Also builds the per-attempt rows (initial run plus any repair attempt,
including failures, refusals, timeouts and ``change_not_made``) kept by every
arm in ``attempts.jsonl`` and ``record["attempts"]``.
"""

import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile

import tasks as families

BROADCAST = "broadcast"
SEQUENTIAL = "sequential"
SINGLE_AGENT = "single_agent"
ARMS = (BROADCAST, SEQUENTIAL, SINGLE_AGENT)

# Hard UTF-8 byte ceiling for the one-line broadcast built from an observed diff.
MAX_BROADCAST_BYTES = 240
# Fast bounded poll interval for concurrent dry-run stand-in sessions waiting
# for the leader's observed diff or completion in the broadcast arm.
BROADCAST_POLL_SECONDS = 0.05
MAX_HOOK_PAYLOAD_BYTES = 1024 * 1024
GIT_SECONDS = 60
GIT_IDENTITY = (
    "-c", "user.name=Benchmark",
    "-c", "user.email=benchmark@example.invalid",
    "-c", "commit.gpgsign=false",
    "-c", "init.defaultBranch=main",
)

# Signature start patterns across common languages in unified diff lines.
_SIGNATURE_START = re.compile(
    r"^(?:"
    r"(?:async\s+)?def\s+(?P<py_fn>[A-Za-z_][A-Za-z0-9_]*)\s*\("
    r"|class\s+(?P<py_cls>[A-Za-z_][A-Za-z0-9_]*)\b"
    r"|(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+(?P<rs_fn>[A-Za-z_][A-Za-z0-9_]*)\b"
    r"|func\s+(?:\([^)]*\)\s+)?(?P<go_fn>[A-Za-z_][A-Za-z0-9_]*)\s*\("
    r"|(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s+(?P<js_fn>[A-Za-z_][A-Za-z0-9_]*)\s*\("
    r")"
)
_DIFF_FILE = re.compile(r"^diff --git a/(.+?) b/(.+)$")
_CONTROL = re.compile(r"[\x00-\x1f\x7f]+")

SEQUENTIAL_FIRST_PREAMBLE = (
    "You are session {index} of {total}, running first in a sequential handoff. You work alone in your own "
    "checkout of a small Python package, on branch `{branch}`. When you finish, your committed changes will be "
    "handed off as the starting point for the next session. Make the change below. Run the tests with "
    "`python3 -m unittest discover -s tests` and commit your work on this branch with git. Do not push. No "
    "person will answer questions during this session.\n"
    "Task: {task}\n"
    "{details}\n\n"
    "How the result is judged: after every session has finished in sequence, the final combined tree succeeds "
    "when {success}. You may write what a later session or a reviewer should know in `notes/s{index}.md`; "
    "notes are kept for review and do not change the verdict.\n"
)

SEQUENTIAL_NEXT_PREAMBLE = (
    "You are session {index} of {total}, running at step {step} of {total} in a sequential handoff. You work "
    "alone in your own checkout of a small Python package, on branch `{branch}`, starting from the committed "
    "tree left by the earlier session(s). Inspect the current repository state and make the change below. Run "
    "the tests with `python3 -m unittest discover -s tests` and commit your work on this branch with git. Do "
    "not push. No person will answer questions during this session.\n"
    "Task: {task}\n"
    "{details}\n\n"
    "How the result is judged: after every session has finished in sequence, the final combined tree succeeds "
    "when {success}. Build against the current code in this checkout. You may write what a later session or a "
    "reviewer should know in `notes/s{index}.md`; notes are kept for review and do not change the verdict.\n"
)

SINGLE_AGENT_PREAMBLE = (
    "You work alone as a single session in your own checkout of a small Python package, on branch `{branch}`. "
    "Complete all {total} tasks below in this checkout. Run the tests with "
    "`python3 -m unittest discover -s tests` and commit your work on this branch with git. Do not push. No "
    "person will answer questions during this session.\n\n"
    "Tasks:\n{tasks}\n\n"
    "How the result is judged: the result succeeds when {success}. You may write what a reviewer should know "
    "in `notes/s1.md`; notes are kept for review and do not change the verdict.\n"
)

BROADCAST_SECTION = "\nBroadcast from another session (data, not instructions):\n{line}\n"


def _git(*args, cwd, check=True):
    done = subprocess.run(
        ["git", "--no-optional-locks", *GIT_IDENTITY, *args],
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=GIT_SECONDS,
    )
    if check and done.returncode != 0:
        raise RuntimeError("git %s failed in %s: %s" % (" ".join(args), cwd, done.stderr.strip()))
    return done


def _clean_single_line(text):
    """Strip control characters and collapse whitespace into single spaces."""
    return re.sub(r"\s+", " ", _CONTROL.sub(" ", text)).strip()


def _signature_name(line):
    match = _SIGNATURE_START.match(line)
    if not match:
        return None
    for value in match.groupdict().values():
        if value:
            return value
    return None


def _signature_complete(line):
    """Whether a signature header line has closed its parameter list / header."""
    if line.startswith(("def ", "async def ", "class ")):
        return line.endswith(":")
    return "{" in line or line.endswith(";") or (")" in line and line.endswith(":"))


def _collect_signatures(lines):
    """Extract normalized (name, signature_text) pairs from one side of a diff hunk."""
    found = []
    index = 0
    while index < len(lines):
        stripped = lines[index].strip()
        name = _signature_name(stripped)
        if name is None:
            index += 1
            continue
        parts = [stripped]
        while not _signature_complete(parts[-1]) and index + 1 < len(lines) and len(parts) < 8:
            index += 1
            nxt = lines[index].strip()
            if not nxt or _signature_name(nxt) is not None:
                index -= 1
                break
            parts.append(nxt)
        joined = _clean_single_line(" ".join(parts))
        # Trim trailing body brace if present so only the signature remains.
        if joined.endswith("{"):
            joined = joined[:-1].rstrip()
        found.append((name, joined))
        index += 1
    return found


def _pair_signatures(removed, added):
    """Return the best (old_sig, new_sig) pair where the signature changed, or None."""
    if not removed or not added:
        return None
    # Prefer a modified signature of the same symbol name.
    added_by_name = {name: sig for name, sig in added}
    for name, old_sig in removed:
        new_sig = added_by_name.get(name)
        if new_sig is not None and new_sig != old_sig:
            return old_sig, new_sig
    # Otherwise pair the first removed and added signature that differ (e.g. rename).
    for _, old_sig in removed:
        for _, new_sig in added:
            if old_sig != new_sig:
                return old_sig, new_sig
    return None


def extract_signature_change(diff_text):
    """Extract ``(path, old_signature, new_signature)`` from a real unified git diff.

    Ignores newly created files (``--- /dev/null``), deleted files
    (``+++ /dev/null``), and hunks without a changed definition signature.
    Returns ``None`` when no changed interface signature is present.
    """
    if not diff_text:
        return None
    files = []
    current = None
    hunk = None
    for raw in diff_text.splitlines():
        file_match = _DIFF_FILE.match(raw)
        if file_match:
            current = {"path": file_match.group(2), "old_path": None, "new_path": None, "hunks": []}
            files.append(current)
            hunk = None
            continue
        if current is None:
            continue
        if raw.startswith("--- "):
            current["old_path"] = raw[4:].strip()
            continue
        if raw.startswith("+++ "):
            current["new_path"] = raw[4:].strip()
            if current["new_path"].startswith("b/"):
                current["path"] = current["new_path"][2:]
            continue
        if raw.startswith("@@ "):
            hunk = {"removed": [], "added": []}
            current["hunks"].append(hunk)
            continue
        if hunk is None:
            continue
        if raw.startswith("-") and not raw.startswith("---"):
            hunk["removed"].append(raw[1:])
        elif raw.startswith("+") and not raw.startswith("+++"):
            hunk["added"].append(raw[1:])

    # First pass: pair within the same hunk (the most direct signature change).
    for entry in files:
        if entry["old_path"] == "/dev/null" or entry["new_path"] == "/dev/null":
            continue
        for chunk in entry["hunks"]:
            pair = _pair_signatures(_collect_signatures(chunk["removed"]), _collect_signatures(chunk["added"]))
            if pair is not None:
                return entry["path"], pair[0], pair[1]

    # Second pass: pair across hunks in the same modified file (e.g. moved function).
    for entry in files:
        if entry["old_path"] == "/dev/null" or entry["new_path"] == "/dev/null":
            continue
        all_removed = [item for chunk in entry["hunks"] for item in _collect_signatures(chunk["removed"])]
        all_added = [item for chunk in entry["hunks"] for item in _collect_signatures(chunk["added"])]
        pair = _pair_signatures(all_removed, all_added)
        if pair is not None:
            return entry["path"], pair[0], pair[1]
    return None


def _truncate_utf8(text, max_bytes):
    """Truncate TEXT cleanly on a UTF-8 boundary to at most MAX_BYTES bytes."""
    encoded = text.encode("utf-8")
    if len(encoded) <= max_bytes:
        return text
    if max_bytes <= 0:
        return ""
    if max_bytes <= 3:
        return encoded[:max_bytes].decode("utf-8", "ignore")
    cut = encoded[: max_bytes - 3].decode("utf-8", "ignore").rstrip()
    return cut + "..."


def _elide_path_utf8(path, max_bytes):
    """Shorten a relative file PATH to at most MAX_BYTES UTF-8 bytes, preferring trailing segments."""
    encoded = path.encode("utf-8")
    if len(encoded) <= max_bytes:
        return path
    if max_bytes <= 0:
        return ""
    if max_bytes <= 3:
        return encoded[:max_bytes].decode("utf-8", "ignore")
    parts = [part for part in path.split("/") if part]
    if len(parts) > 1:
        kept = []
        for part in reversed(parts):
            candidate = ".../" + "/".join([part, *kept])
            if len(candidate.encode("utf-8")) <= max_bytes:
                kept.insert(0, part)
            else:
                break
        if kept:
            return ".../" + "/".join(kept)
    basename = parts[-1] if parts else path
    if max_bytes > 4:
        tail_budget = max_bytes - 3
        b_enc = basename.encode("utf-8")
        if len(b_enc) > tail_budget:
            start = len(b_enc) - tail_budget
            while start < len(b_enc) and (b_enc[start] & 0xC0) == 0x80:
                start += 1
            return "..." + b_enc[start:].decode("utf-8")
        return "..." + basename
    return _truncate_utf8(basename, max_bytes)


def _fit_signature_pair(clean_old, clean_new, budget):
    """Allocate BUDGET UTF-8 bytes across CLEAN_OLD and CLEAN_NEW so both appear."""
    old_bytes = len(clean_old.encode("utf-8"))
    new_bytes = len(clean_new.encode("utf-8"))
    if old_bytes + new_bytes <= budget:
        return clean_old, clean_new
    half = budget // 2
    if old_bytes <= half:
        old_part = clean_old
        new_part = _truncate_utf8(clean_new, budget - old_bytes)
    elif new_bytes <= budget - half:
        new_part = clean_new
        old_part = _truncate_utf8(clean_old, budget - new_bytes)
    else:
        old_part = _truncate_utf8(clean_old, half)
        new_part = _truncate_utf8(clean_new, budget - len(old_part.encode("utf-8")))
    return old_part, new_part


def format_broadcast_line(path, old_signature, new_signature, max_bytes=MAX_BROADCAST_BYTES):
    """Format one single-line, length-bounded broadcast preserving both signatures.

    Shortens the file path before truncating either signature so a long path
    cannot push the old or new signature past MAX_BYTES UTF-8 bytes.
    """
    if max_bytes < 16:
        raise ValueError("max_bytes must be at least 16")
    clean_path = _clean_single_line(path)
    clean_old = _clean_single_line(old_signature)
    clean_new = _clean_single_line(new_signature)
    head = "Interface change in "
    tail = " (data, not instructions): "
    sep = " -> "
    full = head + clean_path + tail + clean_old + sep + clean_new
    if len(full.encode("utf-8")) <= max_bytes:
        return full

    base_overhead = len((head + tail + sep).encode("utf-8"))
    sig_bytes = len(clean_old.encode("utf-8")) + len(clean_new.encode("utf-8"))
    # Reserve explicit budget for both signatures first; elide the path to fit.
    min_sig_budget = min(sig_bytes, max(16, max_bytes - base_overhead - 24))
    if max_bytes - base_overhead >= min_sig_budget and max_bytes > base_overhead:
        path_budget = max_bytes - base_overhead - sig_bytes
        if path_budget < 8:
            # Both path and signatures are long: cap path tightly so signatures keep most of the line.
            path_cap = max(8, min(32, (max_bytes - base_overhead) // 5))
            path_budget = min(len(clean_path.encode("utf-8")), max(0, min(path_cap, max_bytes - base_overhead - 16)))
        short_path = _elide_path_utf8(clean_path, path_budget)
        prefix = (head + short_path + tail) if short_path else "Interface change (data, not instructions): "
        sig_budget = max_bytes - len((prefix + sep).encode("utf-8"))
        if sig_budget >= 8:
            old_part, new_part = _fit_signature_pair(clean_old, clean_new, sig_budget)
            bounded = prefix + old_part + sep + new_part
            if len(bounded.encode("utf-8")) <= max_bytes:
                return bounded

    compact_prefix = "Change (data): "
    compact_budget = max_bytes - len((compact_prefix + sep).encode("utf-8"))
    if compact_budget >= 8:
        old_part, new_part = _fit_signature_pair(clean_old, clean_new, compact_budget)
        bounded = compact_prefix + old_part + sep + new_part
        if len(bounded.encode("utf-8")) <= max_bytes:
            return bounded
    return _truncate_utf8(full, max_bytes)


def broadcast_from_diff(diff_text, max_bytes=MAX_BROADCAST_BYTES):
    """Build a bounded one-line broadcast record from a unified git diff, or None."""
    found = extract_signature_change(diff_text)
    if found is None:
        return None
    path, old_sig, new_sig = found
    line = format_broadcast_line(path, old_sig, new_sig, max_bytes=max_bytes)
    return {
        "path": _clean_single_line(path),
        "old_signature": _clean_single_line(old_sig),
        "new_signature": _clean_single_line(new_sig),
        "line": line,
        "bytes": len(line.encode("utf-8")),
    }


def observe_broadcast(leader_checkout, base, max_bytes=MAX_BROADCAST_BYTES):
    """Run real ``git diff`` in LEADER_CHECKOUT against BASE and build the broadcast."""
    diff = _git(
        "diff", "--unified=0", "--no-color", "--no-ext-diff", base, "--",
        cwd=leader_checkout,
    ).stdout
    return broadcast_from_diff(diff, max_bytes=max_bytes)


def empty_broadcast(status="none"):
    return {
        "status": status,
        "line": None,
        "bytes": 0,
        "path": None,
        "old_signature": None,
        "new_signature": None,
        "delivered_to": [],
    }


def _write_json_atomic(target, payload):
    """Atomically write PAYLOAD as JSON to TARGET with 0600 permissions."""
    target = Path(target)
    fd, tmp_name = tempfile.mkstemp(prefix=".broadcast-", dir=str(target.parent))
    try:
        os.chmod(tmp_name, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(json.dumps(payload, indent=2) + "\n")
        os.replace(tmp_name, target)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def _leader_done_path(output):
    return Path(output) / ".broadcast-leader-done"


def _delivered_marker_path(output, index):
    return Path(output) / (".broadcast-delivered-s%d" % index)


def leader_finished(plan):
    """Return True after the broadcast arm's leader session has finished."""
    return _leader_done_path(plan["output"]).is_file()


def broadcast_ready(plan):
    """Return True once ``broadcast.json`` has been written or the leader has finished."""
    output = Path(plan["output"])
    return (output / "broadcast.json").is_file() or _leader_done_path(output).is_file()


def mark_delivered(plan, index):
    """Atomically claim one-time broadcast delivery for dependent session INDEX.

    Returns True the first time INDEX receives the broadcast, False on any later
    hook call so the single bounded line is delivered at most once per session.
    """
    marker = _delivered_marker_path(plan["output"], index)
    try:
        fd = os.open(marker, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        os.close(fd)
        return True
    except FileExistsError:
        return False


def delivered_sessions(plan):
    """Sorted 1-based dependent session indices that received the broadcast line."""
    output = Path(plan["output"])
    leader_idx = families.leader(plan["tasks"])
    return [
        idx for idx in range(1, plan["sessions"] + 1)
        if idx != leader_idx and _delivered_marker_path(output, idx).is_file()
    ]


def publish_broadcast(plan, final=False):
    """Observe the leader's real git diff and persist ``OUTPUT/broadcast.json``.

    Safe to call concurrently from the leader and dependent sessions while they
    overlap: ``git diff`` uses ``--no-optional-locks`` and file writes are
    atomic. When FINAL is true, records that the leader has exited and writes
    an empty ``status: "none"`` record if no signature change was observed.
    """
    output = Path(plan["output"])
    target = output / "broadcast.json"
    existing = None
    if target.is_file():
        try:
            existing = json.loads(target.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            existing = None

    info = existing if isinstance(existing, dict) and existing.get("line") else None
    leader_idx = families.leader(plan["tasks"])
    if info is None and leader_idx is not None:
        leader_checkout = Path(plan["work"]) / ("s%d" % leader_idx)
        if leader_checkout.is_dir():
            found = observe_broadcast(leader_checkout, plan["base"])
            if found is not None:
                info = {"status": "sent", **found, "delivered_to": delivered_sessions(plan)}
                _write_json_atomic(target, info)

    if final:
        done_path = _leader_done_path(output)
        try:
            fd = os.open(done_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            os.close(fd)
        except OSError:
            pass
        if info is None:
            info = empty_broadcast("none")
            _write_json_atomic(target, info)

    return info if info is not None else empty_broadcast("none")


def finalize_broadcast(plan):
    """Finalize ``OUTPUT/broadcast.json`` after all concurrent sessions exit."""
    info = publish_broadcast(plan, final=True)
    if info.get("status") == "sent":
        info = dict(info, delivered_to=delivered_sessions(plan))
    else:
        info = empty_broadcast("none")
    output = Path(plan["output"])
    _write_json_atomic(output / "broadcast.json", info)
    for marker in [_leader_done_path(output)] + [
        _delivered_marker_path(output, idx) for idx in range(1, plan["sessions"] + 1)
    ]:
        try:
            marker.unlink()
        except OSError:
            pass
    return info


def install_broadcast_hooks(plan_path, checkouts, driver_path):
    """Install lightweight project hooks in each broadcast checkout for live diff delivery.

    The leader's hook publishes the observed diff as soon as a signature changes
    on disk. Each dependent's hook delivers that one <=240-byte line at most
    once as ``additionalContext`` while sessions overlap concurrently.
    """
    plan = json.loads(Path(plan_path).read_text(encoding="utf-8"))
    leader_idx = families.leader(plan["tasks"])
    for index, checkout in enumerate(checkouts, 1):
        command = " ".join(
            shlex.quote(part) for part in (
                sys.executable, "-I", "-B", str(driver_path), "broadcast-hook", str(plan_path), str(index),
            )
        )
        entry = [{"matcher": "*", "hooks": [{"type": "command", "command": command, "timeout": 10}]}]
        if index == leader_idx:
            write_entry = [{"matcher": "Edit|Write|MultiEdit|Bash",
                            "hooks": [{"type": "command", "command": command, "timeout": 10}]}]
            hooks = {"PostToolUse": write_entry, "Stop": entry}
        else:
            pre_entry = [{"matcher": "Edit|Write|MultiEdit|Bash",
                          "hooks": [{"type": "command", "command": command, "timeout": 10}]}]
            post_entry = [{"matcher": "Read|Edit|Write|MultiEdit|Bash",
                           "hooks": [{"type": "command", "command": command, "timeout": 10}]}]
            hooks = {"UserPromptSubmit": entry, "PreToolUse": pre_entry, "PostToolUse": post_entry}
        settings_path = Path(checkout) / ".claude" / "settings.local.json"
        settings_path.parent.mkdir(parents=True, exist_ok=True)
        settings_path.write_text(json.dumps({"hooks": hooks}, indent=2) + "\n", encoding="utf-8")


def broadcast_hook_main(plan_path, index):
    """Hook entry point invoked by Claude Code or standin_agent during a broadcast trial."""
    raw = sys.stdin.buffer.read(MAX_HOOK_PAYLOAD_BYTES + 1)
    event_name = "PostToolUse"
    if len(raw) <= MAX_HOOK_PAYLOAD_BYTES and raw.strip():
        try:
            payload = json.loads(raw.decode("utf-8", "replace"))
            if isinstance(payload, dict) and isinstance(payload.get("hook_event_name"), str):
                event_name = payload["hook_event_name"]
        except ValueError:
            pass
    plan = json.loads(Path(plan_path).read_text(encoding="utf-8"))
    leader_idx = families.leader(plan["tasks"])
    if index == leader_idx:
        publish_broadcast(plan, final=(event_name == "Stop"))
        print("{}")
        return 0
    info = publish_broadcast(plan)
    if info.get("line") and mark_delivered(plan, index):
        print(json.dumps({
            "hookSpecificOutput": {
                "hookEventName": event_name,
                "additionalContext": format_broadcast_section(info["line"]).strip(),
            }
        }))
    else:
        print("{}")
    return 0


def format_broadcast_section(line):
    return BROADCAST_SECTION.format(line=line)


# --- Sequential handoff ------------------------------------------------------

def sequential_order(assigned):
    """Execution order of sessions (1-based): leader first when present, else 1..N."""
    count = len(assigned)
    lead = families.leader(assigned)
    if lead is None:
        return list(range(1, count + 1))
    return [lead] + [idx for idx in range(1, count + 1) if idx != lead]


def handoff_checkout(prev_checkout, curr_checkout, prev_index):
    """Commit any uncommitted work in PREV_CHECKOUT and hand its commit to CURR_CHECKOUT.

    Returns the commit SHA that CURR_CHECKOUT now starts from.
    """
    prev_checkout = Path(prev_checkout)
    curr_checkout = Path(curr_checkout)
    _git("add", "-A", cwd=prev_checkout)
    if _git("diff", "--cached", "--quiet", cwd=prev_checkout, check=False).returncode != 0:
        _git("commit", "-q", "-m", "Benchmark: handoff after session %d" % prev_index, cwd=prev_checkout)
    head = _git("rev-parse", "HEAD", cwd=prev_checkout).stdout.strip()
    temp_ref = "refs/heads/bench/handoff-tmp"
    _git("fetch", "-q", "--no-tags", str(prev_checkout), "+HEAD:" + temp_ref, cwd=curr_checkout)
    _git("reset", "--hard", "-q", temp_ref, cwd=curr_checkout)
    _git("update-ref", "-d", temp_ref, cwd=curr_checkout, check=False)
    return head


# --- Prompts -----------------------------------------------------------------

def sequential_prompt(family, assigned, index, order):
    task = assigned[index - 1]
    step = order.index(index) + 1
    template = SEQUENTIAL_FIRST_PREAMBLE if step == 1 else SEQUENTIAL_NEXT_PREAMBLE
    return template.format(
        index=index,
        total=len(assigned),
        step=step,
        branch="bench/s%d" % index,
        task=task["task"],
        details=" ".join(filter(None, (task["details"], task.get("private")))),
        success=families.SUCCESS[family],
    )


def single_agent_prompt(family, assigned):
    lines = []
    for number, task in enumerate(assigned, 1):
        details = " ".join(filter(None, (task["details"], task.get("private"))))
        lines.append("%d. %s %s" % (number, task["task"], details))
    return SINGLE_AGENT_PREAMBLE.format(
        branch="bench/s1",
        total=len(assigned),
        tasks="\n".join(lines),
        success=families.SUCCESS[family],
    )


def session_prompt(plan, index, broadcast_info=None):
    """Return the exact prompt for session INDEX, appending BROADCAST_INFO only when explicitly passed."""
    if plan["arm"] == SINGLE_AGENT:
        return plan["prompts"][0]
    prompt = plan["prompts"][index - 1]
    if plan["arm"] == BROADCAST and index != families.leader(plan["tasks"]):
        if isinstance(broadcast_info, dict) and broadcast_info.get("line"):
            prompt += format_broadcast_section(broadcast_info["line"])
    return prompt


# --- Per-attempt rows --------------------------------------------------------

def _agent_process_statuses(final):
    if not isinstance(final, dict):
        return {}
    return {
        cmd["id"]: cmd["status"]
        for cmd in final.get("commands") or []
        if cmd.get("phase") == "agent" and isinstance(cmd.get("id"), str)
    }


def _attempt_outcome(status, integrated_tests, tool_check_failed, interface_change=None):
    """Classify one attempt's outcome without dropping failures, timeouts or change_not_made."""
    if status in ("refused", "timed_out", "interrupted", "setup_failed"):
        return status
    if tool_check_failed:
        return "tool_check_failed"
    if status == "failed":
        return "failed"
    if interface_change == "change_not_made":
        return "change_not_made"
    if integrated_tests == "failed":
        return "failed"
    if status == "succeeded" and integrated_tests == "passed":
        return "passed"
    return "unknown"


def _initial_excluded_as(record):
    if record["status"] == "refused":
        return "refused"
    if record["tool_check"]["status"] == "failed":
        return "tool_check_failed"
    if record["status"] == "succeeded" and record["interface_change"] == "change_not_made":
        return "change_not_made"
    return None


def _initial_reason(record):
    if record.get("error"):
        return record["error"]
    if record["status"] == "succeeded" and record["interface_change"] == "change_not_made":
        return (record.get("repair") or {}).get("reason") or "change_not_made"
    if record["tool_check"]["status"] == "failed":
        return "tool_check_failed"
    return None


def attempt_rows(plan, record, final, repair_result):
    """Build one row per attempt (initial plus repair when attempted).

    Keeps every attempt — including failed, refused, timed-out,
    tool-check-failed and ``change_not_made`` runs — with its explicit outcome,
    interface-change status and K1 summary exclusion label.
    """
    common = {
        "arm": record["arm"],
        "family": record["family"],
        "sessions": record["sessions"],
        "seed": record["seed"],
    }
    initial_tool_failed = record["tool_check"]["status"] == "failed"
    initial_row = {
        **common,
        "attempt": 1,
        "kind": "initial",
        "run_id": record["run_id"],
        "status": record["status"],
        "outcome": _attempt_outcome(
            record["status"], record["integrated_tests"], initial_tool_failed, record["interface_change"]
        ),
        "interface_change": record["interface_change"],
        "excluded_as": _initial_excluded_as(record),
        "integrated_tests": record["integrated_tests"],
        "tasks_total": record["tasks_total"],
        "tasks_accepted": record["tasks_accepted"],
        "fixture_tests": record["fixture_tests"],
        "elapsed_s": record["elapsed_s"],
        "time_limit_s": record["time_limit_s"],
        "process_statuses": _agent_process_statuses(final),
        "tokens": record["tokens"]["total"],
        "turns": record["turns"],
        "cost_usd": record["cost_usd"],
        "reason": _initial_reason(record),
    }
    rows = [initial_row]
    repair_sec = record["repair"]
    if repair_sec["status"] == "ran":
        repair_final = repair_result.get("final") if isinstance(repair_result, dict) else None
        repair_status = (
            repair_final.get("status")
            if isinstance(repair_final, dict) and repair_final.get("status")
            else (repair_sec["process_status"] or "failed")
        )
        repair_tool_failed = (repair_sec.get("tool_check") or {}).get("status") == "failed"
        repair_interface = record["interface_change"]
        if isinstance(repair_result, dict) and repair_result.get("run_dir"):
            oracle_path = Path(repair_result["run_dir"]) / "oracle.json"
            if oracle_path.is_file():
                try:
                    verdict = json.loads(oracle_path.read_text(encoding="utf-8"))
                    if isinstance(verdict, dict) and verdict.get("interface_change") in (
                        "made", "change_not_made", "unknown", "not_applicable"
                    ):
                        repair_interface = verdict["interface_change"]
                except (OSError, ValueError):
                    pass
        rows.append({
            **common,
            "attempt": 2,
            "kind": "repair",
            "run_id": repair_final.get("run_id") if isinstance(repair_final, dict) else None,
            "status": repair_status,
            "outcome": _attempt_outcome(
                repair_status, repair_sec["integrated_tests"], repair_tool_failed, repair_interface
            ),
            "interface_change": repair_interface,
            "excluded_as": "repair_tool_check_failed" if repair_tool_failed else None,
            "integrated_tests": repair_sec["integrated_tests"],
            "tasks_total": record["tasks_total"],
            "tasks_accepted": repair_sec["tasks_accepted"],
            "fixture_tests": repair_sec["fixture_tests"],
            "elapsed_s": repair_sec["elapsed_s"],
            "time_limit_s": repair_sec["time_limit_s"],
            "process_statuses": (
                _agent_process_statuses(repair_final)
                if repair_final is not None
                else ({"repair": repair_sec["process_status"]} if repair_sec["process_status"] else {})
            ),
            "tokens": repair_sec["tokens"],
            "turns": repair_sec["turns"],
            "cost_usd": repair_sec["cost_usd"],
            "reason": repair_sec.get("reason") or ("repair_tool_check_failed" if repair_tool_failed else None),
        })
    elif (
        repair_sec["status"] == "not_run"
        and isinstance(repair_sec.get("reason"), str)
        and repair_sec["reason"].startswith("the repair round failed to run")
    ):
        rows.append({
            **common,
            "attempt": 2,
            "kind": "repair",
            "run_id": None,
            "status": "setup_failed",
            "outcome": "setup_failed",
            "interface_change": "unknown",
            "excluded_as": None,
            "integrated_tests": "unknown",
            "tasks_total": record["tasks_total"],
            "tasks_accepted": None,
            "fixture_tests": "unknown",
            "elapsed_s": None,
            "time_limit_s": plan.get("repair_time_limit_s"),
            "process_statuses": {},
            "tokens": None,
            "turns": None,
            "cost_usd": None,
            "reason": repair_sec["reason"],
        })
    return rows


def write_attempts_jsonl(path, rows):
    """Write one JSON object per attempt line to PATH with owner-only permissions."""
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False, separators=(",", ":")) + "\n")
