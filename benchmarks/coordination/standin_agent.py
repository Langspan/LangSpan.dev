#!/usr/bin/env python3
"""The dry-run stand-in for an agent session. It makes no model call.

``standin_agent.py PLAN SESSION MODE`` applies one of the edit lists its
task defines (see tasks.py) in the current directory:

- ``ignore`` makes the edit a session would make knowing nothing of its
  peers, whatever its arm told it.
- ``hedge`` makes the edit that holds up whatever peers do, without
  knowing: for a contradiction task, its value set locally and the shared
  default kept, as the pilot's sessions did.
- ``workaround`` makes a changer finish without the interface change, as
  the third pilot's did by subtracting two one-argument calls. Every other
  task makes the same edit as ``ignore``.
- ``follow`` reads the information its arm gives about peers: in the
  awareness-only arm, the peer task text in its prompt; in the LangSpan arm,
  the briefings LangSpan's hooks return and ``langspan brief``. When that
  information matches the task's trigger, it makes the edit the task's
  details ask for; otherwise it makes the same edit as ``ignore``.

Where Claude Code project hooks are installed (``.claude/settings.local.json``),
it runs them as Claude Code would around each read and edit, so the
LangSpan arm's dry run passes through LangSpan's real hooks, coordinator and
event log. Unlike a host, it waits for each hook's decision past the hook's
configured timeout (see HOOK_SECONDS), so the dry run's result does not
depend on how loaded the machine is. When a hook returns, any process it
left in its group is ended, and a signal that stops the stand-in first
ends the hook it is running: SIGTERM, then SIGKILL (see TERM_SECONDS), so
that the driver's ``hook-log`` wrapper can end the hook it runs in a group
of its own. A ``follow`` session there whose task depends
on a peer's first waits, within a bound, until LangSpan has told it every
peer's task. Before it ends it waits until every peer shows edits and
LangSpan's interface notice its task expects (the task's ``notice``) has
arrived, so that no peer acts before it could have been told of this one; a
session in any other mode waits only until every peer shows edits, using
nothing it hears, so its hooks can brief it before it ends; a
session whose task changes an interface (``leads``) waits until every peer
has ended, so its change stays in flight while they work. When the notice
tells it of the change only after its edit, it makes the informed edit then.
Outside ``follow``, a session whose task uses a changed interface edits only
once the changing session shows edits (see main).
A refused edit is read again and retried once, then skipped. Where its
sessions land by pushing (a shared checkout, or the push_contention family)
it then commits the files it edited and pushes them, as Bash calls (see
shared_checkout.py); in the LangSpan arm those calls pass through LangSpan's
hooks, and a push routed to landing runs the landing command. It prints a
short transcript in the shape of ``claude -p --output-format stream-json``:
a first line listing its tools, as Claude Code's does, each edit's
``tool_use`` and ``tool_result``, and the result line last.
"""

import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parent))

import interface_arms  # noqa: E402
import shared_checkout  # noqa: E402
import tasks  # noqa: E402

# How long the stand-in waits for one hook. A host gives a hook its
# configured timeout (5 s for LangSpan's) and goes on without it; the
# stand-in waits for its decision up to this bound instead, so a loaded
# machine that starts a hook late does not change what the dry run does.
# A hook still running at the bound is ended with every process it started.
HOOK_SECONDS = 30
# How long a hook's process group has to end after SIGTERM, before SIGKILL.
# The driver's `hook-log` wrapper runs its hook in another group, which no
# signal to the wrapper's group reaches: on SIGTERM the wrapper ends that
# group, and SIGKILL at once would leave it running. The wait ends as soon
# as the group is empty.
TERM_SECONDS = 2
BRIEF_SECONDS = 10
# How long a following session waits to hear from its peers, per phase, when
# its plan gives no session time limit. With one, every wait may run until
# WAIT_MARGIN_SECONDS before the driver would stop the session: on a loaded
# machine, a peer's edit and LangSpan's index of it can take longer than any
# fixed wait, and a wait that ran out would make the session act uninformed
# instead of failing for the reason it did.
WAIT_SECONDS = 75
WAIT_MARGIN_SECONDS = 30
POLL_SECONDS = 1
MAX_PEERS = 16


def hook_commands(settings, event, tool):
    """The foreground command hooks for EVENT. A background hook (`async`
    or `asyncRewake`, such as LangSpan's between-step watcher) is left out:
    the stand-in has no model for it to wake, and run in the foreground it
    would hold every prompt."""
    for entry in settings.get("hooks", {}).get(event, []):
        matcher = entry.get("matcher") or "*"
        if matcher == "*" or tool is None or re.fullmatch(matcher, tool):
            for hook in entry.get("hooks", []):
                if hook.get("type") == "command" and not (hook.get("async") or hook.get("asyncRewake")):
                    yield hook["command"], hook.get("timeout", HOOK_SECONDS)


# The hook running now, if any. Its process group is outside the runner's,
# so the stand-in ends it before it exits on a signal (see stop_on_signal).
RUNNING = []
# Set while a hook starts. A signal can arrive once `Popen` has started the
# hook but before it is in RUNNING; it waits in PENDING until then, as in
# the driver's `hook-log`, so its group is still ended. Blocking the signal
# instead would leave it blocked in the hook too, which inherits the mask.
STARTING = False
PENDING = []


def signal_group(process, signum):
    """Whether SIGNUM reached a member of PROCESS's group."""
    try:
        os.killpg(process.pid, signum)
        return True
    except (ProcessLookupError, PermissionError):
        return False


def kill_group(process):
    """End every process in PROCESS's group: SIGTERM, then SIGKILL to
    whatever is left after TERM_SECONDS. A group already empty gets
    neither, so a reused ID is not signaled."""
    if not signal_group(process, signal.SIGTERM):
        return
    deadline = time.monotonic() + TERM_SECONDS
    while time.monotonic() < deadline:
        # An unreaped leader would keep the group in existence.
        process.poll()
        if not signal_group(process, 0):
            return
        time.sleep(0.01)
    signal_group(process, signal.SIGKILL)


def run_hook(command, payload, cwd):
    """Run one hook in a process group of its own, for up to HOOK_SECONDS.
    Returns stdout, stderr and exit code, with no code when it was ended.
    Every process left in the hook's group when it returns is ended too
    (see kill_group), so a background child the hook started cannot act
    after the call."""
    global STARTING
    STARTING = True
    try:
        process = subprocess.Popen(["/bin/sh", "-c", command], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, cwd=cwd, text=True, start_new_session=True)
        RUNNING.append(process)
    finally:
        STARTING = False
        if PENDING:
            stop_on_signal(PENDING[0], None)
    try:
        stdout, stderr = process.communicate(payload, timeout=HOOK_SECONDS)
        return stdout, stderr, process.returncode
    except subprocess.TimeoutExpired:
        kill_group(process)
        stdout, stderr = process.communicate()
        return stdout, stderr + "\nhook exceeded %d s" % HOOK_SECONDS, None
    finally:
        # The leader is reaped, but its group ID is not reused while any
        # member of the group is alive, so this reaches only the hook's own.
        kill_group(process)
        RUNNING.remove(process)


def stop_on_signal(signum, _frame):
    """End the running hook's process group, then die of SIGNUM. The runner
    stops an attempt by signaling the stand-in's group, which does not
    reach the hook's. SIGKILL cannot be caught; the runner sends SIGTERM
    first. The hook's group has its SIGTERM before any wait, so a wrapper
    there ends its own hook even when the runner kills the stand-in
    during the wait. One that arrives while a hook starts waits for it
    (see STARTING)."""
    if STARTING:
        PENDING.append(signum)
        return
    for process in list(RUNNING):
        # A reaped leader's PID can be reused; its group is no longer ours.
        if process.returncode is None:
            kill_group(process)
    signal.signal(signum, signal.SIG_DFL)
    os.kill(os.getpid(), signum)


class Session:
    def __init__(self, settings, log, cwd=None):
        self.settings = settings
        self.log = log
        self.cwd = cwd or os.getcwd()
        self.session_id = str(uuid.uuid4())
        self.calls = 0
        self.admission_deadline = None
        self.refusals = []
        self.context = []
        # Hooks that took longer than their host timeout.
        self.late_hooks = 0
        # Whether the last `langspan brief` showed an undelivered notice.
        self.owed = False

    def fire(self, event, tool=None, tool_input=None, tool_use_id=None, **extra):
        """Run every matching hook; return True when one refuses the call."""
        payload = {"session_id": self.session_id, "cwd": self.cwd, "hook_event_name": event, **extra}
        if tool is not None:
            payload.update(tool_name=tool, tool_input=tool_input, tool_use_id=tool_use_id)
        denied, self.reason = False, None
        self.admission_coverage, self.admission_detail = None, "no matching hook"
        for command, timeout in hook_commands(self.settings, event, tool):
            self.calls += 1
            started = time.monotonic()
            stdout, stderr, code = run_hook(command, json.dumps(payload), self.cwd)
            elapsed = time.monotonic() - started
            late = elapsed > timeout
            self.late_hooks += late
            try:
                output = json.loads(stdout).get("hookSpecificOutput", {}) if stdout.strip() else {}
            except (ValueError, AttributeError):
                output = {}
            decision = output.get("permissionDecision") if isinstance(output, dict) else None
            context = output.get("additionalContext") if isinstance(output, dict) else None
            if isinstance(context, str):
                self.context.append(context)
            reason = output.get("permissionDecisionReason") if isinstance(output, dict) else None
            if decision == "deny" and isinstance(reason, str):
                self.reason = reason
            denied |= decision == "deny" or code == 2
            coverage, detail = "timeout" if code is None else "unknown", stderr.strip() or "hook exited %s without an admission report" % code
            for line in stderr.splitlines():
                try:
                    reply = json.loads(line)
                except ValueError:
                    continue
                if isinstance(reply, dict) and reply.get("event") == "langspan_hook":
                    coverage, detail = reply.get("coverage", "unknown"), reply.get("detail") or detail
            if self.admission_coverage in (None, "admitted"):
                self.admission_coverage, self.admission_detail = coverage or "unknown", detail
                if code is None:
                    self.admission_coverage, self.admission_detail = "timeout", stderr.strip()
                elif code != 0 and coverage == "admitted":
                    self.admission_coverage = "unknown"
            self.log.write(json.dumps({"event": event, "tool": tool, "tool_use_id": tool_use_id,
                                       "session_id": self.session_id, "coverage": coverage, "detail": detail,
                                       "exit_code": code, "decision": decision, "stdout": stdout[:4000], "stderr": stderr,
                                       "elapsed_ms": round(elapsed * 1000, 1), "late": late}) + "\n")
            self.log.flush()
        return denied

    def refused(self, tool, tool_input, tool_use_id):
        """Run the PreToolUse hooks for one call: the refusal's reason, as
        the host shows it to the agent, or None when the call may run."""
        if not self.fire("PreToolUse", tool, tool_input, tool_use_id):
            return None
        return self.reason or "refused by a hook"

    def read(self, path):
        self.fire("PostToolUse", "Read", {"file_path": str(path.resolve())}, "read-" + uuid.uuid4().hex)

    def edit_refused(self, tool, tool_input, call):
        """Replay a fail-open pre-hook with identical input before applying its edit."""
        while True:
            denied = self.fire("PreToolUse", tool, tool_input, call)
            if denied or self.admission_deadline is None or self.admission_coverage == "admitted":
                return denied
            remaining = self.admission_deadline - time.monotonic()
            retry = self.admission_coverage in ("unknown", "unavailable", "timeout") and remaining > POLL_SECONDS
            self.log.write(json.dumps({"event": "wait", "phase": "admission", "tool_use_id": call,
                                       "session_id": self.session_id, "detail": self.admission_detail,
                                       "outcome": "retry" if retry else "failed"}) + "\n")
            self.log.flush()
            if not retry:
                raise RuntimeError("session %s missed admission for %s: %s" %
                                   (self.session_id, tool_input["file_path"], self.admission_detail))
            time.sleep(POLL_SECONDS)

    def edit(self, path, tool, tool_input, apply):
        """Make one edit through the hooks, printing its call and result as
        Claude Code's stream-json does: a refused call's result is an error."""
        for attempt in (1, 2):
            call = "edit-" + uuid.uuid4().hex
            print(json.dumps({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": call, "name": tool, "input": tool_input}]}}), flush=True)
            denied = self.edit_refused(tool, tool_input, call)
            if not denied:
                apply()
            print(json.dumps({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": call, "is_error": denied,
                 "content": "refused by a hook" if denied else "done"}]}}), flush=True)
            if not denied:
                self.fire("PostToolUse", tool, tool_input, call)
                return True
            self.refusals.append({"path": str(path), "attempt": attempt})
            self.read(path)
        return False


def peer_caller_indexed(session, peers, symbol, expected=1):
    """Whether at least EXPECTED peer workspaces' source indexes have scanned
    and hold a reference to SYMBOL in a file outside the fixture's original
    callers."""
    langspan = shutil.which("langspan")
    if not langspan or not os.environ.get("LANGSPAN_STATE_DIR") or not symbol:
        return True
    baseline = set(tasks.CONFIG_USERS)
    indexed = 0
    for peer in peers.values():
        ws = peer.get("workspace_id")
        if not ws:
            continue
        try:
            done = subprocess.run([langspan, "graph", "references", ws, symbol, "--json"],
                                  capture_output=True, text=True, timeout=BRIEF_SECONDS, cwd=session.cwd)
            outcome = json.loads(done.stdout)["outcome"]
            cov = outcome.get("coverage") or {}
            refs = outcome.get("references") or []
            if cov.get("scanned") and cov.get("current_files") == cov.get("indexable_files") \
                    and any(str(ref.get("path", "")) not in baseline for ref in refs):
                indexed += 1
        except (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError):
            continue
    return indexed >= expected


def session_state(session):
    """This session's `(registered, activity_row)` from `langspan status --json`,
    or None if the coordinator could not be queried."""
    langspan = shutil.which("langspan")
    if not langspan or not os.environ.get("LANGSPAN_STATE_DIR"):
        return True, {"summary": True, "ended": True}
    try:
        done = subprocess.run([langspan, "status", "--json"],
                              capture_output=True, text=True, timeout=BRIEF_SECONDS, cwd=session.cwd)
        state = json.loads(done.stdout)["outcome"]["state"]
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError):
        return None
    sid = "claude-code." + session.session_id
    return sid in (state.get("sessions") or {}), (state.get("activity") or {}).get(sid)


def start_session(session, prompt, sharing, deadline):
    """Fire `SessionStart` and `UserPromptSubmit`, retrying if either hook
    timed out fail-open under CPU load before registering the session and its
    prompt summary with the coordinator (issue #955). Otherwise `wait_for`'s
    `langspan brief` returns empty until a later hook runs, deadlocking peers."""
    session.fire("SessionStart", source="startup")
    session.fire("UserPromptSubmit", prompt=prompt)
    if not sharing:
        return
    expect_summary = bool(prompt.strip()) and "--prompt-summary off" not in json.dumps(session.settings)
    for _ in range(5):
        got = session_state(session)
        if got is not None:
            registered, row = got
            if registered and (not expect_summary or (isinstance(row, dict) and bool(row.get("summary")))):
                return
        if time.monotonic() > deadline:
            return
        time.sleep(POLL_SECONDS)
        if got is None or not got[0]:
            session.fire("SessionStart", source="startup")
        session.fire("UserPromptSubmit", prompt=prompt)


def end_session(session, sharing, deadline):
    """Fire `SessionEnd`, retrying if its hook timed out fail-open before
    recording the end with the coordinator (issue #955)."""
    session.fire("SessionEnd", reason="other")
    if not sharing:
        return
    for _ in range(5):
        got = session_state(session)
        if got is not None:
            registered, row = got
            if not registered or not isinstance(row, dict) or row.get("ended") is True:
                return
        if time.monotonic() > deadline:
            return
        time.sleep(POLL_SECONDS)
        session.fire("SessionEnd", reason="other")


def briefed_peers(session):
    """The peers in this session's `langspan brief`, by session (sessions
    in one checkout share a workspace): the task line each was last heard
    with and whether it shows edits. The brief delivers nothing; it also
    sets `session.owed`, whether it shows an interface notice the session's
    hooks have not delivered yet."""
    langspan = shutil.which("langspan")
    if not langspan or not os.environ.get("LANGSPAN_STATE_DIR"):
        return {}
    try:
        done = subprocess.run([langspan, "brief", "claude-code." + session.session_id, "--max-peers", str(MAX_PEERS),
                               "--json", "--request-id", "standin-brief-" + uuid.uuid4().hex],
                              capture_output=True, text=True, timeout=BRIEF_SECONDS, cwd=session.cwd)
        briefing = json.loads(done.stdout)["outcome"]["briefing"]
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError):
        return {}
    session.owed = bool(briefing.get("inflight") or briefing.get("interface_changes"))
    peers = {}
    for peer in briefing.get("peers") or []:
        peers[str(peer.get("session_id") or peer.get("workspace_id"))] = {
            "task": peer.get("summary"),
            "ended": peer.get("ended") is True,
            "edited": bool(peer.get("editing") or peer.get("recent")),
            "workspace_id": peer.get("workspace_id"),
        }
    return peers


def wait_deadline(plan, started):
    """When a wait ends: WAIT_MARGIN_SECONDS before the session's time limit
    from STARTED, or WAIT_SECONDS from now for a plan without one."""
    limit = plan.get("time_limit_s")
    if isinstance(limit, (int, float)) and limit > WAIT_MARGIN_SECONDS:
        return started + limit - WAIT_MARGIN_SECONDS
    return time.monotonic() + WAIT_SECONDS


def wait_for(session, phase, peers_expected, ready, deadline, also=lambda: True, read_owed=False):
    """Poll LangSpan until READY holds for every expected peer and ALSO
    holds, or until DEADLINE (monotonic). Each poll is a `langspan brief`,
    which delivers nothing. With READ_OWED, once READY holds and ALSO
    still waits for a notice, a poll whose brief shows a notice the hooks
    have not delivered reads a file the task uses, as an agent's would, so
    the hooks deliver it. Reading on every poll instead added each peer's
    every intermediate state to the session's context, as many times as a
    loaded machine let the polls run (issue #955).
    The session's log gets a `wait` line for PHASE whenever what was heard
    changes, and one when the wait ends, saying whether it ran out.
    Returns what was heard."""
    heard, logged, started = {}, None, time.monotonic()

    def log(outcome):
        session.log.write(json.dumps({"event": "wait", "phase": phase, "outcome": outcome,
                                      "elapsed_s": round(time.monotonic() - started, 1),
                                      "expected": peers_expected, "heard": heard}) + "\n")
        session.log.flush()

    while True:
        for name, peer in briefed_peers(session).items():
            # A peer's task line goes once it ends; keep the one heard before.
            heard[name] = dict(peer, task=peer["task"] or heard.get(name, {}).get("task"))
        ready_met = len([name for name, peer in heard.items() if ready(peer)]) >= peers_expected
        if ready_met and also():
            log("met")
            return heard
        if time.monotonic() > deadline:
            log("timed_out")
            return heard
        if heard != logged:
            log("waiting")
            logged = json.loads(json.dumps(heard))
        if read_owed and ready_met and session.owed:
            session.read(Path("shelf") / "settings.py")
        time.sleep(POLL_SECONDS)


def in_checkout_files(plan, task):
    """In one checkout (shared, sequential handoff, or single_agent), whether a
    file in this checkout already shows the peer change its trigger depends on,
    as a real session reads a changed signature or file from disk. Other setups
    learn of it only through what their arm tells."""
    if plan.get("isolation") != "shared" and plan.get("arm") not in (
            interface_arms.SEQUENTIAL, interface_arms.SINGLE_AGENT):
        return False
    for name in task.get("reads", []):
        try:
            if re.search(task["trigger"], Path(name).read_text(encoding="utf-8")):
                return True
        except OSError:
            continue
    if task.get("role") == "new_caller":
        try:
            config_text = Path("shelf/config.py").read_text(encoding="utf-8")
            if ("def " + tasks.NEW_NAME + "(") in config_text and ("def " + tasks.OLD_NAME + "(") not in config_text:
                return True
        except OSError:
            pass
    if task.get("role") == "duplicate" and task.get("owns"):
        if Path(task["owns"][0]).is_file():
            return True
    return False


def apply_edits(session, ops):
    """Make each edit of OPS through SESSION; return the paths edited."""
    edited = []
    for op in ops:
        for name in op.get("paths", [op.get("path")]):
            path = Path(name)
            if op["op"] == "write":
                path.parent.mkdir(parents=True, exist_ok=True)
                content = op["content"]
                done = session.edit(path, "Write", {"file_path": str(path.resolve()), "content": content},
                                    lambda: path.write_text(content, encoding="utf-8"))
            else:
                session.read(path)
                before = path.read_text(encoding="utf-8")
                if op["old"] not in before:
                    continue
                after = before.replace(op["old"], op["new"]) if op.get("all") else before.replace(op["old"], op["new"], 1)
                done = session.edit(path, "Edit", {"file_path": str(path.resolve()), "old_string": op["old"],
                                                   "new_string": op["new"], "replace_all": bool(op.get("all"))},
                                    lambda: path.write_text(after, encoding="utf-8"))
            if done:
                edited.append(name)
    return edited


def edit_list(mode, informed, task):
    """Which of TASK's edit lists a session in MODE makes: the informed one
    once told, the mode's own where the task has one, else `ignore`."""
    if informed:
        return "follow"
    if mode == "hedge" or (mode == "workaround" and "workaround" in task["standin"]):
        return mode
    return "ignore"


def land(plan, index, session, sharing, paths):
    """Land PATHS by committing only this session's work and pushing, as its
    prompt asks. Each rejection means a peer landed, so as many tries as
    sessions always land. In the LangSpan arm its Bash calls pass through
    LangSpan's hooks, which route the push of its branch to landing, and in
    one checkout `commit --mine` commits only this session's lines, named
    by its session as the hook knows it."""
    mine = ["langspan commit --mine -m 'Session %d' --session claude-code.%s" % (index, session.session_id)] \
        if sharing and plan.get("isolation") == "shared" else None
    return shared_checkout.commit_and_push(
        sorted(set(paths)), index, attempts=max(shared_checkout.MAX_PUSH_ATTEMPTS, plan["sessions"]),
        hooks=session if session.settings else None,
        push="git push origin HEAD:main" if plan.get("isolation") == "worktree" else "git push origin main",
        commit=mine)


def claim(session, index, deadline):
    """Claim the first open item of the backlog for session INDEX, with an
    Edit through SESSION as an agent would: its number, or None when none
    is open or DEADLINE (monotonic) passed. An item a peer claimed first,
    or a refused edit, is read again and the then first open item tried."""
    path = Path(tasks.BACKLOG_FILE)
    while time.monotonic() < deadline:
        session.read(path)
        number = next((int(number) for mark, number in tasks.ITEM.findall(path.read_text(encoding="utf-8"))
                       if not mark.strip()), None)
        if number is None:
            return None
        old, new = "- [ ] %d. " % number, "- [%d] %d. " % (index, number)

        def apply():
            text = path.read_text(encoding="utf-8")
            if old in text:
                path.write_text(text.replace(old, new, 1), encoding="utf-8")
        if session.edit(path, "Edit", {"file_path": str(path.resolve()), "old_string": old, "new_string": new},
                        apply) and new in path.read_text(encoding="utf-8"):
            return number
        time.sleep(POLL_SECONDS)
    return None


def work_single_agent(plan, mode, session):
    """Single-agent arm: one session given all task specs works through them
    in handoff order (leader first when present), applying each task's edits
    through SESSION."""
    edited = []
    any_informed = False
    order = interface_arms.sequential_order(plan["tasks"])
    for idx in order:
        task = plan["tasks"][idx - 1]
        for name in task.get("reads", []):
            session.read(Path(name))
        others = "\n".join(
            "%s %s %s" % (peer["task"], peer["details"], peer.get("private") or "")
            for peer_idx, peer in enumerate(plan["tasks"], 1) if peer_idx != idx
        )
        informed = mode == "follow" and "trigger" in task and (
            re.search(task["trigger"], others) is not None or in_checkout_files(plan, task)
        )
        any_informed |= informed
        edited += apply_edits(session, task["standin"][edit_list(mode, informed, task)])
    return edited, any_informed


def work_backlog(plan, index, mode, session, sharing, deadline):
    """The backlog family's loop: claim the first open item, make its edit,
    land it with the claim, and take the next, until none is open or
    DEADLINE. A `follow` session makes an item's informed edit when the
    other items or its hooks' briefings match the item's trigger, or the
    file the item reads shows the change. Returns the items it claimed."""
    claimed = []
    while (number := claim(session, index, deadline)) is not None:
        claimed.append(number)
        item = plan["backlog"][number - 1]
        for name in item.get("reads", []):
            session.read(Path(name))
        others = re.sub(r"(?m)^- \[[^\]\n]*\] %d\. .*$" % number, "",
                        Path(tasks.BACKLOG_FILE).read_text(encoding="utf-8"))
        informed = mode == "follow" and "trigger" in item and (
            re.search(item["trigger"], "\n".join([others] + session.context)) is not None
            or in_checkout_files(plan, item))
        edited = apply_edits(session, item["standin"][edit_list(mode, informed, item)])
        land(plan, index, session, sharing, edited + [tasks.BACKLOG_FILE])
    return claimed


def repair(plan):
    """The repair round's stand-in, in the combined tree: every task's
    informed edit, in session order, skipping a replacement whose result
    is already there. It does not resolve Git's conflict markers, so a tree
    with a refused merge stays broken."""
    print(json.dumps({"type": "system", "subtype": "init", "session_id": str(uuid.uuid4()), "model": "standin",
                      "tools": plan.get("allowed_tools", []), "mcp_servers": []}), flush=True)
    edited = []
    for task in plan["tasks"]:
        for op in task["standin"]["follow"]:
            for name in op.get("paths", [op.get("path")]):
                path = Path(name)
                if op["op"] == "write":
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(op["content"], encoding="utf-8")
                else:
                    before = path.read_text(encoding="utf-8") if path.is_file() else ""
                    if op["old"] not in before or op["new"] in before:
                        continue
                    count = -1 if op.get("all") else 1
                    path.write_text(before.replace(op["old"], op["new"], count), encoding="utf-8")
                if name not in edited:
                    edited.append(name)
    print(json.dumps({
        "type": "result", "subtype": "success", "is_error": False, "num_turns": 1,
        "result": "Stand-in repair edit of %s." % (", ".join(edited) or "nothing"),
        "session_id": str(uuid.uuid4()), "permission_denials": [],
        "standin": {"mode": "repair", "edited": edited},
    }))
    return 0


def main(argv):
    if len(argv) == 3 and argv[2] == "repair":
        return repair(json.loads(Path(argv[0]).read_text(encoding="utf-8")))
    if len(argv) != 3 or argv[2] not in ("ignore", "follow", "hedge", "workaround"):
        print("usage: standin_agent.py PLAN SESSION ignore|follow|hedge|workaround, or PLAN 0 repair",
              file=sys.stderr)
        return 2
    for signum in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(signum, stop_on_signal)
    started = time.monotonic()
    plan = json.loads(Path(argv[0]).read_text(encoding="utf-8"))
    deadline = wait_deadline(plan, started)
    index, mode = int(argv[1]), argv[2]
    task = plan["tasks"][index - 1]
    prompt = interface_arms.session_prompt(plan, index)
    hooks_file = Path(".claude/settings.local.json")
    settings = json.loads(hooks_file.read_text(encoding="utf-8")) if hooks_file.is_file() else {}
    log_path = Path(os.environ.get("LANGSPAN_BENCH_RUN_DIR", ".")) / ("standin-s%d.jsonl" % index)
    informed, revised, heard = False, False, {}
    session_id = str(uuid.uuid4())
    # Claude Code's first event lists the session's tools; the tool guard checks it.
    print(json.dumps({"type": "system", "subtype": "init", "session_id": session_id, "model": "standin",
                      "tools": plan.get("allowed_tools", []), "mcp_servers": []}), flush=True)
    with open(log_path, "a", encoding="utf-8") as log:
        session = Session(settings, log)
        session.session_id = session_id
        if plan.get("arm") == "langspan":
            session.admission_deadline = deadline
        broadcast_arm = plan.get("arm") == interface_arms.BROADCAST
        sharing = bool(settings) and not broadcast_arm and shutil.which("langspan") is not None
        start_session(session, prompt, sharing, deadline)
        if "backlog" in plan:
            claimed = work_backlog(plan, index, mode, session, sharing, deadline)
            session.fire("Stop", stop_hook_active=False)
            end_session(session, sharing, deadline)
            print(json.dumps({
                "type": "result", "subtype": "success", "is_error": False, "num_turns": 1,
                "result": "Stand-in %s work on backlog items %s." % (mode, claimed),
                "session_id": session.session_id, "permission_denials": [],
                "standin": {"mode": mode, "items": claimed, "hook_calls": session.calls,
                            "late_hooks": session.late_hooks, "refusals": session.refusals},
            }))
            return 0
        if plan.get("arm") == interface_arms.SINGLE_AGENT:
            edited, informed = work_single_agent(plan, mode, session)
            session.fire("Stop", stop_hook_active=False)
            end_session(session, sharing, deadline)
            print(json.dumps({
                "type": "result", "subtype": "success", "is_error": False, "num_turns": 1,
                "result": "Stand-in %s single-agent edit of %s." % (mode, ", ".join(edited) or "nothing"),
                "session_id": session.session_id, "permission_denials": [],
                "standin": {"mode": mode, "informed": informed, "revised": False, "peers_heard": [],
                            "hook_calls": session.calls, "late_hooks": session.late_hooks,
                            "refusals": session.refusals, "edited": edited},
            }))
            return 0
        # The whole prompt but the session's own task counts, as it would
        # for a real agent, so peer information leaking into the shared
        # text shows in a dry run. Its own task comes first; a peer given the
        # same task (duplicate_pickup) keeps its copy in the peer list.
        shared = prompt.replace(task["task"], "", 1).replace(task["details"], "", 1)

        def told():
            information = "\n".join(
                [shared] + session.context + [peer["task"] for peer in heard.values() if peer["task"]])
            return "trigger" in task and (re.search(task["trigger"], information) is not None
                                          or in_checkout_files(plan, task))

        # Only a task that depends on its peers' work waits to hear of it.
        if mode == "follow" and sharing and "trigger" in task:
            heard = wait_for(session, "tasks", plan["sessions"] - 1, lambda peer: bool(peer["task"]), deadline)
        # Issue #955: outside `follow`, the session that changes an interface
        # and the sessions that use it edit in a set order. When timing set
        # it, a new caller in flight before the rename sometimes held the
        # rename (`rename_held`). By default the changing session edits
        # first. LANGSPAN_STANDIN_ORDER=caller_first makes it wait until its
        # peers show edits and LangSpan's index has found a new call.
        has_leader = any(t.get("leads") for t in plan["tasks"])
        order = os.environ.get("LANGSPAN_STANDIN_ORDER", "leader_first")
        if sharing and mode != "follow" and has_leader:
            if order == "caller_first":
                if task.get("leads"):
                    symbol = tasks.OLD_NAME if plan.get("family") == "rename_vs_new_caller" else None
                    wait_for(session, "callers_edited", plan["sessions"] - 1, lambda peer: peer["edited"], deadline,
                             also=lambda: peer_caller_indexed(session, briefed_peers(session), symbol,
                                                              plan["sessions"] - 1))
            elif not task.get("leads"):
                wait_for(session, "leads_edited", 1, lambda peer: peer["edited"], deadline)
        for name in task.get("reads", []):
            session.read(Path(name))
        informed = mode == "follow" and told()
        if mode == "follow" and broadcast_arm and plan.get("stagger_s") and not task.get("leads") and not informed:
            while not told() and not interface_arms.leader_finished(plan) and time.monotonic() < deadline:
                if interface_arms.broadcast_ready(plan):
                    session.read(Path("shelf") / "settings.py")
                    if told():
                        break
                time.sleep(interface_arms.BROADCAST_POLL_SECONDS)
            if not told() and interface_arms.broadcast_ready(plan):
                session.read(Path("shelf") / "settings.py")
            informed = told()
        if mode == "follow" and sharing and plan.get("stagger_s") and task.get("notice") \
                and plan.get("isolation") != "shared" and not informed:
            # Issue #955: a staggered session starts once the changing one
            # has had its head start, but its reads can come before
            # LangSpan's index has scanned its new worktree, so they carry
            # no notice yet. It waits until LangSpan has one for it and
            # reads again to be told, so its first write is the informed
            # one however loaded the machine is.
            wait_for(session, "notice", 0, lambda peer: True, deadline, told, read_owed=True)
            informed = told()
        edited = apply_edits(session, task["standin"][edit_list(mode, informed, task)])
        if mode == "follow" and broadcast_arm and not task.get("leads") and not informed:
            while not told() and not interface_arms.leader_finished(plan) and time.monotonic() < deadline:
                if interface_arms.broadcast_ready(plan):
                    session.read(Path("shelf") / "settings.py")
                    if told():
                        break
                time.sleep(interface_arms.BROADCAST_POLL_SECONDS)
            if not told() and interface_arms.broadcast_ready(plan):
                session.read(Path("shelf") / "settings.py")
            if told():
                informed = revised = True
                edited += apply_edits(session, task["standin"]["follow"])
        if sharing and mode != "follow":
            # A session that ignores its peers still ends only once every
            # peer shows edits, so its hooks had the chance to brief it. It
            # makes no use of what it hears. Ending at once raced the
            # coordinator's scan of the peers' edits, and a run with no
            # briefing at all failed on a loaded machine.
            wait_for(session, "edited", plan["sessions"] - 1, lambda peer: peer["edited"], deadline)
            # One read once they do, so its hooks brief it of their edits.
            session.read(Path("shelf") / "settings.py")
        if mode == "follow" and sharing:
            if task.get("leads"):
                # Peers learn of this session's change while it is in
                # flight, so it stays until every peer has ended.
                wait_for(session, "ended", plan["sessions"] - 1, lambda peer: peer["ended"], deadline)
            else:
                # A peer that shows edits has finished waiting for this one.
                # A notice the task expects arrives with a later briefing.
                # In one checkout no notice comes: the change is in the
                # checkout's own file, which the session reads (issue #845).
                notice = task.get("notice")
                if plan.get("isolation") == "shared":
                    notice = None
                wait_for(session, "edited", plan["sessions"] - 1, lambda peer: peer["edited"], deadline,
                         lambda: not notice or any(re.search(notice, text) for text in session.context),
                         read_owed=True)
            if not informed and told():
                # Told only after its edit, as by an alert at the write:
                # an agent that follows it fixes its call.
                informed = revised = True
                edited += apply_edits(session, task["standin"]["follow"])
        if shared_checkout.lands_by_pushing(plan.get("isolation"), plan.get("family")) and edited:
            land(plan, index, session, sharing, edited)
        session.fire("Stop", stop_hook_active=False)
        end_session(session, sharing, deadline)
    print(json.dumps({
        "type": "result", "subtype": "success", "is_error": False, "num_turns": 1,
        "result": "Stand-in %s edit of %s." % (mode, ", ".join(edited) or "nothing"),
        "session_id": session.session_id, "permission_denials": [],
        "standin": {"mode": mode, "informed": informed, "revised": revised, "peers_heard": sorted(heard),
                    "hook_calls": session.calls, "late_hooks": session.late_hooks,
                    "refusals": session.refusals, "edited": edited},
    }))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
