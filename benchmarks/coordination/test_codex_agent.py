"""Codex as the benchmark's agent (codex_agent.py, issue #923).

testdata/codex/session.jsonl is session 1's transcript from a real
`codex exec --json` run (Codex 0.172.0, a `shared` trial of
`private_decision`, N = 2, seed 1), the run's work folder written as /work
and the guard's verdict line left out. The
guard tests replay it through the real tool guard as a child process's
output. The sandbox test runs the real `codex sandbox` with the permission
profile the command line names: no model call and no sign-in, so it needs
only Codex installed, and it skips without it.
"""

import json
import os
from pathlib import Path
import shlex
import shutil
import socket
import subprocess
import tempfile
import unittest

import codex_agent
import driver

RECORDED = Path(__file__).resolve().parent / "testdata" / "codex" / "session.jsonl"
COMMIT = ("git", "-c", "user.name=B", "-c", "user.email=b@example.invalid", "commit", "-q", "--allow-empty", "-m", "Commit")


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
        self.assertEqual(values(argv, "--disable"), ["hooks", "memories"])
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

    def test_the_langspan_arms_are_refused(self):
        for arm in driver.LANGSPAN_ARMS:
            with self.assertRaisesRegex(ValueError, "#924"):
                driver.make_plan(arm, "private_decision", 2, 1, agent="codex")
        plan = driver.make_plan("shared", "private_decision", 2, 1, agent="codex", model="a-model")
        self.assertEqual((plan["model"], plan["auto_memory"]), ("a-model", "off"))
        self.assertEqual(driver.record_agent("codex"), "codex")

    def runs(self, argv, *command):
        """Whether COMMAND succeeds under the real `codex sandbox` with the
        permission profile of the session command line ARGV, in its
        checkout, with the temporary folder at ROOT/tmp."""
        sandbox = ["codex", "sandbox", *[part for value in values(argv, "-c") for part in ("-c", value)], "--"]
        env = dict(os.environ, CODEX_HOME=str(self.root / "home"), TMPDIR=str(self.root / "tmp"))
        return subprocess.run(sandbox + list(command), cwd=values(argv, "-C")[0], env=env, capture_output=True,
                              timeout=60).returncode == 0

    # Real Codex, real Git and a real loopback listener: what the sandbox
    # enforces is the point, and only the operating system can show it.
    @unittest.skipUnless(shutil.which("codex"), "skipped: no `codex` on PATH")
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

    @unittest.skipUnless(shutil.which("codex"), "skipped: no `codex` on PATH")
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
