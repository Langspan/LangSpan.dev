"""Real subprocess controls for native receipt, leader, stdout and process-group lifetimes."""
import json
import os
from pathlib import Path
import signal
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import native_host


RESULT={"type":"result","session_id":"fixture","subtype":"success","is_error":False,
        "usage":{"input_tokens":3,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0},
        "total_cost_usd":0.01}


class Completion(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup)
        self.root=Path(self.temp.name);self.host=self.root/"fixture"
        self.cfg=self.root/"config";self.cfg.mkdir()
        self.tmp=self.root/"tmp";self.tmp.mkdir()

    def invoke(self, script, seconds=3):
        self.host.write_text("#!"+sys.executable+"\nimport os,sys,time\nsys.stdin.read()\n"
                             + "print("+repr(json.dumps(RESULT))+",flush=True)\n"+script)
        self.host.chmod(0o700)
        with mock.patch.object(native_host.hosts,"executable",return_value=self.host):
            phase,events=native_host.invoke("claude",self.root,self.tmp,self.cfg,"objective",seconds,9)
        self.assertEqual(events,[RESULT])
        self.assertTrue(phase["native_success_receipt"])
        self.assertEqual((phase["tokens"],phase["usd"]),(5,.01))
        return phase

    def test_queued_receipt_and_zero_exit(self):
        p=self.invoke("")
        self.assertIsNone(p["failure"]); self.assertTrue(p["orderly_host_exit"])
        self.assertTrue(p["stdout_eof"]); self.assertFalse(p["group_kill_sent"])

    def test_receipt_and_nonzero_exit(self):
        p=self.invoke("sys.exit(7)")
        self.assertEqual(p["failure"],"provider_or_incomplete")
        self.assertEqual(p["leader_returncode"],7);self.assertFalse(p["orderly_host_exit"])

    def test_receipt_with_live_leader_at_deadline(self):
        p=self.invoke("time.sleep(10)",seconds=.65)
        self.assertEqual(p["failure"],"time_limit");self.assertFalse(p["leader_exited_before_cleanup"])
        self.assertTrue(p["group_kill_sent"]);self.assertFalse(p["orderly_host_exit"])

    def test_eof_while_leader_lives(self):
        p=self.invoke("os.close(1);time.sleep(10)",seconds=.65)
        self.assertEqual(p["failure"],"time_limit");self.assertTrue(p["stdout_eof"])
        self.assertFalse(p["orderly_host_exit"])

    def test_lingering_same_group_writers_are_cleaned_even_if_stdout_closed(self):
        for close_fd in (True,False):
            with self.subTest(close_fd=close_fd):
                script=("if not os.fork():\n"
                        + (" os.close(1)\n" if close_fd else "")
                        + " time.sleep(.9)\n open('late-write','w').close()\n os._exit(0)\nos._exit(0)\n")
                p=self.invoke(script,seconds=4)
                self.assertLess(p["elapsed_s"],2);self.assertEqual(p["leader_returncode"],0)
                self.assertTrue(p["group_kill_sent"]);self.assertFalse(p["orderly_host_exit"])
                self.assertIn(p["failure"],("stdout_open_after_host_exit","background_process_after_host_exit"))
                time.sleep(1);self.assertFalse((self.root/"late-write").exists())

    def test_foreign_group_pipe_holder_returns_without_claiming_cleanup(self):
        # The fixture owns and cleans this deliberately detached process itself.
        try:
            p=self.invoke("""if not os.fork():
 os.setsid()
 open('detached','w').write(str(os.getpid()))
 time.sleep(10)
 os._exit(0)
while not os.path.exists('detached'): time.sleep(.01)
os._exit(0)
""")
            self.assertEqual(p["failure"],"stdout_open_after_host_exit")
            self.assertLess(p["elapsed_s"],2);self.assertFalse(p["group_kill_sent"])
            self.assertTrue(p["leader_exited_before_cleanup"]);self.assertFalse(p["orderly_host_exit"])
        finally:
            marker=self.root/"detached"
            if marker.exists():
                try:os.kill(int(marker.read_text()),signal.SIGKILL)
                except ProcessLookupError:pass


if __name__=="__main__":
    unittest.main()
