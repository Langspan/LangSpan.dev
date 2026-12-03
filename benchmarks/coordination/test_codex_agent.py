"""Codex as the benchmark's agent (codex_agent.py, issues #923 and #924).

testdata/codex/session.jsonl is session 1's transcript from a real
`codex exec --json` run (Codex 0.172.0, a `shared` trial of
`private_decision`, N = 2, seed 1), the run's work folder written as /work
and the guard's verdict line left out. The
guard tests replay it through the real tool guard as a child process's
output. The sandbox tests run the real `codex sandbox` with the permission
profile the command line names, and the hook and skill tests real Codex
with no sign-in and a model provider at a closed local port: no model call
and no network, so they need only Codex installed, and skip without it.
"""

import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

import codex_agent
import driver
from test_driver import langspan_binary

RECORDED = Path(__file__).resolve().parent / "testdata" / "codex" / "session.jsonl"
COMMIT = ("git", "-c", "user.name=B", "-c", "user.email=b@example.invalid", "commit", "-q", "--allow-empty", "-m", "Commit")
# A model provider no request leaves the machine for: Codex starts the
# session, runs its start hooks and then retries this closed port. Its
# plugin catalogue, which it would fetch from the network, is off.
OFFLINE = ["-c", 'model_providers.offline={name="offline", base_url="http://127.0.0.1:9/v1", wire_api="responses"}',
           "-c", 'model_provider="offline"', "--disable", "plugins", "--disable", "remote_plugin"]
needs_codex = unittest.skipUnless(shutil.which("codex"), "skipped: no `codex` on PATH")


def values(argv, flag):
    return [argv[index + 1] for index, value in enumerate(argv[:-1]) if value == flag]


class CodexAgent(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="codex-agent-"))
        self.addCleanup(shutil.rmtree, self.root)

    def guard(self, lines):
        """LINES, a transcript, replayed by an agent through the tool guard;
        its exit code and the transcript the guard passed on."""
        source = self.root / "source.jsonl"
        source.write_text("".join(line + "\n" for line in lines))
        transcript = self.root / "transcript.jsonl"
        with open(transcript, "wb") as sink:
            code = driver.guard_session(["/bin/sh", "-c", "cat " + shlex.quote(str(source))], dict(os.environ),
                                        driver.session_tools("worktrees"), sink, stop_seconds=2)
        return code, transcript.read_text()

    def test_the_command_line_loads_nothing_but_the_sign_in_and_never_approves(self):
        argv = codex_agent.argv("codex", "Do it", "/w/s1", ["/w/s2"], ["/w/origin.git"], "a-model")
        self.assertEqual(argv[:2], ["codex", "exec"])
        for flag in ("--json", "--ephemeral", "--ignore-user-config", "--ignore-rules"):
            self.assertIn(flag, argv)
        self.assertEqual(sorted(values(argv, "--disable")), ["hooks", "memories"])
        configs = values(argv, "-c")
        for setting in ('approval_policy="never"', 'web_search="disabled"', 'default_permissions="benchmark"'):
            self.assertIn(setting, configs)
        profile, = [value for value in configs if value.startswith("permissions.benchmark.filesystem=")]
        for path, mode in ((":root", "read"), ("/w/s1", "write"), ("/w/s1/.git", "write"), ("/w/origin.git", "write"),
                           ("/w/s2", "deny")):
            self.assertIn("%s = %s" % (json.dumps(path), json.dumps(mode)), profile)
        self.assertEqual(values(argv, "-C"), ["/w/s1"])
        self.assertEqual(values(argv, "--model"), ["a-model"])
        self.assertEqual(argv[-2:], ["--", "Do it"])
        self.assertFalse(set(argv) & set(codex_agent.FORBIDDEN_FLAGS))
        self.assertNotIn("--model", codex_agent.argv("codex", "Do it", "/w/s1"))

    def test_the_recorded_session_passes_the_tool_guard(self):
        code, text = self.guard(RECORDED.read_text().splitlines())
        self.assertEqual(code, 0, text)
        self.assertEqual(driver.tool_check(text), {"status": "passed", "unexpected": []})

    def test_the_tool_guard_stops_a_session_at_an_item_kind_it_does_not_allow(self):
        lines = RECORDED.read_text().splitlines()
        call = json.dumps({"type": "item.started", "item": {"id": "item_x", "type": "mcp_tool_call",
                                                            "server": "s", "tool": "t", "status": "in_progress"}})
        code, text = self.guard(lines[:2] + [call] + lines[2:])
        self.assertEqual(code, driver.TOOL_CHECK_EXIT)
        self.assertEqual(driver.tool_check(text), {"status": "failed", "unexpected": ["item: mcp_tool_call"]})
        # Stopped at the call: nothing after it was passed on.
        self.assertNotIn("turn.completed", text)

    def test_a_session_that_never_starts_a_thread_fails_the_check(self):
        lines = [line for line in RECORDED.read_text().splitlines() if '"thread.started"' not in line]
        code, text = self.guard(lines)
        self.assertEqual(code, driver.TOOL_CHECK_EXIT)
        self.assertEqual(driver.tool_check(text)["status"], "failed")

    def test_the_record_reads_tokens_and_the_answer_and_leaves_the_rest_unmeasured(self):
        text = RECORDED.read_text()
        events = [json.loads(line) for line in text.splitlines()]
        reported = [event["usage"] for event in events if event["type"] == "turn.completed"]
        answers = [event["item"]["text"] for event in events
                   if event["type"] == "item.completed" and event["item"]["type"] == "agent_message"]
        totals = driver.session_totals(driver.session_results(text))
        self.assertEqual(totals["results"], len(reported))
        cached = sum(usage["cached_input_tokens"] for usage in reported)
        written = sum(usage["cache_write_input_tokens"] for usage in reported)
        self.assertEqual(totals["tokens"], {
            "input": sum(usage["input_tokens"] for usage in reported) - cached - written,
            "output": sum(usage["output_tokens"] for usage in reported),
            "cache_creation": written, "cache_read": cached})
        self.assertEqual(totals["final"]["result"], answers[-1])
        self.assertFalse(totals["final"]["is_error"])
        for unmeasured in ("cost_usd", "duration_ms", "turns", "denials"):
            self.assertIsNone(totals[unmeasured], unmeasured)
        # Each command is a Bash call, so the push it ran is counted.
        commands = [event["item"] for event in events
                    if event["type"] == "item.completed" and event["item"]["type"] == "command_execution"]
        pushed = [item for item in commands if "git push" in item["command"]]
        self.assertTrue(pushed)
        self.assertEqual(driver.shared_checkout.push_counts(driver.transcript_events(text))["attempts"], len(pushed))

    def test_a_failed_turn_is_an_error_and_impossible_usage_is_unmeasured(self):
        failed, = codex_agent.stream_json([{"type": "turn.failed", "error": {"message": "stream disconnected"}}])
        self.assertTrue(failed["is_error"])
        self.assertIsNone(failed["usage"])
        for usage in ({"input_tokens": 5, "cached_input_tokens": 6, "cache_write_input_tokens": 0, "output_tokens": 1},
                      {"input_tokens": 5, "cached_input_tokens": 1, "output_tokens": 1},
                      {"input_tokens": -1, "cached_input_tokens": 0, "cache_write_input_tokens": 0, "output_tokens": 1}):
            self.assertIsNone(codex_agent.usage(usage), usage)

    def test_codex_runs_the_local_langspan_arms(self):
        for arm in driver.REMOTE_ARMS:
            with self.assertRaisesRegex(ValueError, arm):
                driver.make_plan(arm, "private_decision", 2, 1, agent="codex")
        for arm in ("langspan", "langspan_shared", "shared"):
            plan = driver.make_plan(arm, "private_decision", 2, 1, agent="codex", model="a-model")
            self.assertEqual((plan["model"], plan["auto_memory"]), ("a-model", "off"))
        self.assertEqual(driver.record_agent("codex"), "codex")

    def test_a_staggered_session_uses_the_hook_hashes_and_skill_recorded_before_the_run(self):
        plan = driver.make_plan("langspan_shared", "private_decision", 2, 1, agent="codex")
        checkout = driver.checkout_of(plan["arm"], self.root, 2)
        hooks = checkout / codex_agent.HOOKS
        hooks.parent.mkdir(parents=True)
        hook = {"type": "command", "command": "true", "timeout": 2}
        hooks.write_text(json.dumps({"hooks": {"SessionStart": [{"hooks": [hook]}]}}))
        plan.update(work=str(self.root), state_dir=str(self.root / "state"), stagger_s=0)
        command = driver.session_argv(plan, 2, "<prompt>", "installed skill")
        plan["agent_commands"] = [[], command]
        plan_path = self.root / "plan.json"
        plan_path.write_text(json.dumps(plan))
        hooks.unlink()
        with mock.patch.dict(os.environ, {codex_agent.HOME_ENV: str(self.root / "home")}), \
             mock.patch.object(driver, "guard_session", return_value=0) as guard:
            self.assertEqual(driver.session_main(plan_path, 2), 0)
        self.assertEqual(guard.call_args.args[0][1:], [*command[1:-1], plan["prompts"][1]])

    def test_shared_ref_storage_is_checked_before_agents_start(self):
        work = self.root
        _, base, checkouts = driver.prepare_fixture(work, 2, "langspan", "push_contention")
        shared = work / "shared"
        driver.check_codex_ref_store(shared, base)
        driver.git("update-ref", "refs/stash", base, cwd=checkouts[1])
        driver.git("pack-refs", "--all", cwd=shared)
        with self.assertRaisesRegex(ValueError, "public base refs"):
            driver.check_codex_ref_store(shared, base)
        packed = shared / ".git" / "packed-refs"
        packed.unlink()
        packed.symlink_to(work / "missing")
        with self.assertRaisesRegex(ValueError, "regular packed-refs"):
            driver.check_codex_ref_store(shared, base)
        with mock.patch.object(driver, "git", return_value=mock.Mock(stdout="reftable")):
            with self.assertRaisesRegex(ValueError, "files ref backend"):
                driver.check_codex_ref_store(shared, base)

    def test_the_record_maps_each_codex_thread_to_its_session(self):
        threads = [[{"type": "thread.started", "thread_id": "t-%d" % index}] for index in (1, 2)]
        hosts = driver.host_sessions(codex_agent.stream_json(events) for events in threads)
        self.assertEqual(hosts, {"t-1": 1, "t-2": 2})
        # LangSpan names a Codex session `codex.` and its thread ID.
        self.assertEqual(driver.session_index("codex.t-2", driver.SHARED_WORKSPACE, hosts), 2)

    def test_a_notice_before_a_codex_patch_of_an_owned_file_is_before_the_write(self):
        task = next(task for task in driver.make_plan("langspan", "private_decision", 2, 1, agent="codex")["tasks"]
                    if "notice" in task)
        owned = task["owns"][0].split("::", 1)[0]
        notice = {"hookSpecificOutput": {"additionalContext":
                                         'In flight in worktree "../s1": function "days_left" changed.'}}
        told = ("UserPromptSubmit", None, "cat >/dev/null; printf %s " + shlex.quote(json.dumps(notice)))
        patch = "*** Begin Patch\n*** Update File: README.md\n@@\n-a\n+b\n*** Add File: %s\n+x\n*** End Patch\n" % owned
        write = ("PreToolUse", {"command": patch}, "cat >/dev/null")
        for order, expected in (((told, write), True), ((write, told), False)):
            log = self.root / ("hooks-%s.jsonl" % expected)
            for event, tool_input, command in order:
                payload = {"hook_event_name": event, "session_id": "t", "cwd": "/work/s2",
                           **({"tool_name": "apply_patch", "tool_input": tool_input} if tool_input else {})}
                # The real wrapper, as a hook process: it keeps the patch's files.
                subprocess.run([sys.executable, "-I", "-B", driver.__file__, "hook-log", str(log), command],
                               input=json.dumps(payload), capture_output=True, text=True, timeout=30, check=True)
            self.assertIs(driver.notice_before_write(task, log), expected)
        entry = next(json.loads(line) for line in log.read_text().splitlines() if '"apply_patch"' in line)
        self.assertEqual(entry["patch_files"], ["/work/s2/README.md", "/work/s2/" + owned])

    def runs(self, argv, *command):
        """Whether COMMAND succeeds under the real `codex sandbox` with the
        permission profile and features of the session command line ARGV, in
        its checkout, with the temporary folder at ROOT/tmp."""
        options = [part for flag in ("-c", "--enable") for value in values(argv, flag) for part in (flag, value)]
        env = dict(os.environ, CODEX_HOME=str(self.root / "home"), TMPDIR=str(self.root / "tmp"))
        return subprocess.run(["codex", "sandbox", *options, "--", *command], cwd=values(argv, "-C")[0], env=env,
                              capture_output=True, timeout=60).returncode == 0

    def langspan_arm(self, sessions=2):
        """A `langspan` trial's worktrees for Codex, with its hooks and the
        run's coordinator running: its plan, checkouts and coordinator."""
        work = self.root / "work"
        work.mkdir()
        for path in (self.root / "tmp", self.root / "home"):
            path.mkdir()
        _, _, clones = driver.prepare_fixture(work, sessions, "langspan")
        for index in range(1, sessions + 1):
            driver.session_temp(work, index).mkdir()
        state = Path(tempfile.mkdtemp(prefix="lsb-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, state, True)
        driver.install_main_hooks(langspan_binary(), state, work, clones, self.root / "hooks.jsonl")
        coordinator = driver.Coordinator(langspan_binary(), state, self.root / "coordinator.log")
        self.addCleanup(coordinator.stop)
        plan = {"agent": "codex", "arm": "langspan", "family": "private_decision", "sessions": sessions,
                "work": str(work), "state_dir": str(state)}
        return plan, clones, coordinator

    # Real Codex, real Git and a real loopback listener: what the sandbox
    # enforces is the point, and only the operating system can show it.
    @needs_codex
    def test_the_sandbox_denies_peers_the_network_and_writes_outside_the_checkout(self):
        checkout, peer, remote = (self.root / name for name in ("s1", "s2", "origin.git"))
        for path in (peer, remote, self.root / "tmp", self.root / "home"):
            path.mkdir()
        subprocess.run(["git", "init", "-q", str(checkout)], check=True)
        (peer / "secret.txt").write_text("peer's work\n")
        argv = codex_agent.argv("codex", "unused", checkout, [peer], [remote])
        listener = socket.socket()
        self.addCleanup(listener.close)
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        connect = "import socket; socket.create_connection(('127.0.0.1', %d), 2)" % listener.getsockname()[1]
        self.assertTrue(self.runs(argv, *COMMIT))
        self.assertTrue(self.runs(argv, "touch", str(remote / "probe")))
        self.assertFalse(self.runs(argv, "cat", str(peer / "secret.txt")))
        self.assertFalse(self.runs(argv, "touch", str(self.root / "outside")))
        self.assertFalse(self.runs(argv, "touch", str(self.root / "tmp" / "probe")))
        self.assertFalse(self.runs(argv, "python3", "-c", connect))

    @needs_codex
    def test_a_langspan_worktree_commits_and_reaches_langspan_but_not_its_peers_or_the_network(self):
        plan, clones, _ = self.langspan_arm()
        argv = driver.session_argv(plan, 1, "unused", "skill")
        git_dir = Path(plan["work"]) / "shared" / ".git"
        # As if session 2 had stashed something: the stash is shared.
        subprocess.run(["git", "update-ref", "refs/stash", "HEAD"], cwd=clones[1], check=True)
        listener = socket.socket()
        self.addCleanup(listener.close)
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        connect = "import socket; socket.create_connection(('127.0.0.1', %d), 2)" % listener.getsockname()[1]
        self.assertTrue(self.runs(argv, *COMMIT))
        self.assertTrue(self.runs(argv, str(langspan_binary()), "status", "--state-dir", plan["state_dir"]))
        self.assertTrue(self.runs(argv, "git", "log", "-1", "main"))
        for name in ("packed-refs", "packed-refs.lock", "packed-refs.new", "config"):
            self.assertFalse(self.runs(argv, "touch", str(git_dir / name)), name)
        self.assertFalse(self.runs(argv, "git", "pack-refs", "--all"))
        # Its own temporary folder, where `langspan land` checks out.
        self.assertTrue(self.runs(argv, "touch", str(driver.session_temp(plan["work"], 1) / "probe")))
        (driver.session_temp(plan["work"], 2) / "note").write_text("peer's\n")
        for peer in (["git", "log", "-1", driver.branch(2)], ["git", "rev-parse", "--verify", "refs/stash"],
                     ["cat", str(git_dir / "worktrees" / "s2" / "HEAD")], ["python3", "-c", connect],
                     ["cat", str(driver.session_temp(plan["work"], 2) / "note")]):
            self.assertFalse(self.runs(argv, *peer), peer)

    @needs_codex
    def test_a_langspan_session_runs_its_checkouts_hooks_and_never_the_sign_in_folders(self):
        plan, clones, coordinator = self.langspan_arm(1)
        ran = self.root / "user-hook-ran"
        user = {"type": "command", "command": "touch " + shlex.quote(str(ran)), "timeout": 5}
        user_hooks = self.root / "home" / "hooks.json"
        user_hooks.write_text(json.dumps(
            {"hooks": {event: [{"hooks": [user]}] for event in ("SessionStart", "UserPromptSubmit")}}))
        (user_hooks.parent / "config.toml").write_text(codex_agent.trust(user_hooks.resolve()) + "\n")
        argv = driver.session_argv(plan, 1, "Say hello.", "skill")
        argv[-2:-2] = OFFLINE
        log = self.root / "hooks.jsonl"
        env = dict(os.environ, CODEX_HOME=str(self.root / "home"), TMPDIR=str(self.root / "tmp"))
        session = subprocess.Popen(argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, start_new_session=True)
        self.addCleanup(session.wait)
        self.addCleanup(os.killpg, session.pid, signal.SIGKILL)
        deadline, events = time.monotonic() + 60, set()
        while events < {"SessionStart", "UserPromptSubmit"} and time.monotonic() < deadline:
            time.sleep(.1)
            lines = log.read_text().splitlines() if log.exists() else []
            events = {json.loads(line)["event"] for line in lines}
        self.assertLessEqual({"SessionStart", "UserPromptSubmit"}, events)
        self.assertFalse(ran.exists(), "the sign-in folder's hooks ran")
        # The main checkout's hook placed the session in its worktree's workspace.
        workspaces = {session["workspace_id"] for key, session in coordinator.state()["sessions"].items()
                      if key.startswith("codex.")}
        self.assertEqual(workspaces, {driver.workspace_id(1)})

    @needs_codex
    def test_the_skill_reaches_the_model_as_developer_instructions(self):
        plan, _, _ = self.langspan_arm(1)
        skill = 'Run `langspan commit --mine`.\n"Quoted" \\ and ünïcode.'
        argv = driver.session_argv(plan, 1, "unused", skill)
        options = [part for value in values(argv, "-c") for part in ("-c", value)] + OFFLINE
        env = dict(os.environ, CODEX_HOME=str(self.root / "home"), TMPDIR=str(self.root / "tmp"))
        shown = subprocess.run(["codex", "debug", "prompt-input", *options, "hi"], cwd=values(argv, "-C")[0], env=env,
                               stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60, check=True)
        developer = [json.dumps(item, ensure_ascii=False) for item in json.loads(shown.stdout)
                     if item.get("role") == "developer"]
        self.assertTrue(any(json.dumps(skill, ensure_ascii=False)[1:-1] in text for text in developer))

    @needs_codex
    def test_the_repair_session_commits_in_its_worktree_and_cannot_write_the_repository(self):
        work = self.root / "work"
        repo = work / "repo"
        for path in (repo, self.root / "tmp", self.root / "home"):
            path.mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        subprocess.run(COMMIT, cwd=repo, check=True)
        checkout, _ = driver.prepare_repair(repo, "HEAD", 0, work)
        argv = driver.repair_argv("codex", "unused", {"agent": "codex", "work": str(work), "sessions": 2,
                                                      "arm": "worktrees", "checkout": str(checkout)})
        self.assertTrue(self.runs(argv, *COMMIT))
        self.assertFalse(self.runs(argv, "touch", str(repo / "probe")))
        self.assertFalse(self.runs(argv, "touch", str(work / "s1")))


if __name__ == "__main__":
    unittest.main()
