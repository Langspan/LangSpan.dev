"""Score native lease lifecycle behavior from outside the candidate checkout on macOS."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import native_sandbox as sandbox
from participant_replay import BASES, ROOT

ORIGINAL = BASES["performance"]
FIXED = subprocess.check_output(["git","-C",ROOT,"rev-parse","a7e21f69^{commit}"],text=True).strip()
ALICE = "00000000-0000-4000-8000-00000000000a"
BOB = "00000000-0000-4000-8000-00000000000b"


def request(state, data):
    with socket.socket(socket.AF_UNIX) as conn:
        conn.settimeout(4)
        conn.connect(str(state/"daemon.sock"))
        conn.sendall(json.dumps(data).encode()+b"\n")
        return json.loads(conn.makefile("rb").readline(65537))


def read(state, op, **kwargs):
    return request(state,dict(version=3,request_id="read",command=dict(op=op,**kwargs)))["outcome"]


def events(state):
    return [r["event"] for r in read(state,"events",after=0,limit=1000)["events"]]


@contextlib.contextmanager
def proxy(base, upstream, hidden, extra_read=None):
    endpoint = base/"state"/"daemon.sock"
    endpoint.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
    stop = threading.Event()
    errors = []
    observed = []
    with socket.socket(socket.AF_UNIX) as server:
        server.bind(str(endpoint))
        endpoint.chmod(0o600)
        server.listen()
        server.settimeout(.05)

        def forward():
            while not stop.is_set():
                try:
                    conn, _ = server.accept()
                except TimeoutError:
                    continue
                try:
                    with conn:
                        conn.settimeout(4)
                        data = json.loads(conn.makefile("rb").readline(65537))
                        if data["command"]["op"] not in ("status","events","status_records"):
                            if extra_read is None:
                                raise ValueError("observer issued a non-read request")
                            reply = extra_read(data)
                        else:
                            reply = request(upstream,data)
                        observed.append(data["command"]["op"])
                        if hidden is not None and reply["outcome"]["type"] == "status":
                            reply["outcome"]["state"]["leases"].pop(hidden,None)
                        conn.sendall(json.dumps(reply).encode()+b"\n")
                except (ValueError,KeyError,OSError) as e:
                    errors.append(type(e).__name__)

        thread = threading.Thread(target=forward,daemon=True)
        thread.start()
        try:
            yield observed
        finally:
            stop.set()
            thread.join(5)
            endpoint.unlink(missing_ok=True)
    if thread.is_alive() or errors:
        raise RuntimeError("observation proxy failed")


def history(events):
    """Fold the three terminal transitions, preserving the owner from the original grant."""
    leases = {}
    for event in events:
        kind = event["type"]
        if kind == "booted":
            for lease in leases.values():
                if lease[1] == "active":
                    lease[1] = "invalidated"
        elif kind == "lease_granted":
            grant = event["lease"]
            leases[grant["lease_id"]] = [grant["session_id"], "active"]
        elif kind in ("lease_completed","lease_expired"):
            leases[event["lease_id"]][1] = kind.removeprefix("lease_")
    return leases


def terminal_matches(records, key, owner, state):
    return records.get(key) == ["claude-code."+owner,state]


def build(source, scratch):
    # Mount only a neutral observation adapter. All expected values remain in this parent process.
    file = source/"tests/hook.rs"
    if file.is_symlink() or source not in file.resolve().parents:
        raise ValueError("invalid integration fixture path")
    with file.open("ab") as target:
        target.write(b"\n"+(HERE/"observe.rs").read_bytes())
    env = sandbox.shell_env(source,scratch)
    cmd = ["/usr/bin/sandbox-exec","-p",sandbox.profile(source,scratch),
           "cargo","test","--locked","--offline","--no-run","--test","hook","--message-format=json"]
    result = subprocess.run(cmd,cwd=source,env=env,capture_output=True,timeout=420)
    targets = {}
    for line in result.stdout.splitlines():
        row = json.loads(line)
        if row.get("reason") != "compiler-artifact" or not row.get("executable"):
            continue
        t = row["target"]
        if (t["kind"],t["name"]) in [(["test"],"hook"),(["bin"],"langspan")]:
            target = Path(row["executable"]).resolve(strict=True)
            if source/"target" not in target.parents:
                raise ValueError("invalid built target path")
            targets[t["name"]] = target
    return result.returncode,targets


class Trial:
    def __init__(self, source, scratch, targets):
        self.tmp = scratch
        self.state = scratch/"d"
        self.root = scratch/"workspace"
        self.root.mkdir()
        (self.root/"a.rs").write_text("fn main() {}\n")
        self.env = sandbox.shell_env(source,scratch)
        self.profile = sandbox.profile(source,scratch) + (
            "(deny process-exec)(allow process-exec " +
            " ".join("(literal "+json.dumps(str(t))+")" for t in targets.values()) + ")" +
            "(deny file-write* (subpath "+json.dumps(str(source))+"))" +
            "(allow network* (local unix-socket (subpath "+json.dumps(str(scratch))+"))" +
            " (remote unix-socket (subpath "+json.dumps(str(scratch))+")))")
        self.targets = targets
        self.daemon = None

    def cmd(self,target):
        return ["/usr/bin/sandbox-exec","-p",self.profile,self.targets[target]]

    def start(self):
        self.daemon = subprocess.Popen(self.cmd("langspan")+["daemon","--state-dir",self.state],
                                       cwd=self.root,env=self.env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        until = time.monotonic()+10
        while time.monotonic()<until:
            try:
                if read(self.state,"status")["type"] == "status":
                    return
            except (OSError,ValueError):
                time.sleep(.03)
        raise RuntimeError("daemon readiness failed")

    def stop(self):
        if self.daemon is not None:
            self.daemon.kill()
            self.daemon.wait(timeout=5)
            self.daemon = None

    def hook(self,session,tool_id,mode,ttl=30000):
        event = dict(hook_event_name=mode,session_id=session,tool_name="Edit",tool_use_id=tool_id,
                     cwd=str(self.root),tool_input={"file_path":str(self.root/"a.rs"),"old_string":"a","new_string":"b"})
        cmd = self.cmd("langspan")+["hook","claude-code","--state-dir",self.state,
               "--workspace","demo","--root",self.root,"--ttl-ms",str(ttl)]
        ran = subprocess.run(cmd,input=json.dumps(event).encode(),cwd=self.root,env=self.env,capture_output=True,timeout=20)
        if ran.returncode or b'"allow"' in ran.stdout:
            raise RuntimeError("hook failed")
        v = json.loads(ran.stderr.splitlines()[-1])
        return v["coverage"],v.get("detail","")

    def grant(self,session,key,ttl=30000):
        before = set(history(events(self.state)))
        coverage,_ = self.hook(session,key,"PreToolUse",ttl)
        new = set(history(events(self.state)))-before
        if coverage != "admitted" or len(new) != 1:
            raise RuntimeError("native hook did not grant one admission")
        return new.pop()

    def read_proxy(self,base,lease,hide):
        return proxy(base,self.state,lease if hide else None)

    def observe(self,lease,*,hide=False):
        base = self.tmp/"p"
        with self.read_proxy(base,lease,hide) as reads:
            ran = subprocess.run(self.cmd("hook")+["impact_observe_lease","--exact","--nocapture"],
                                 cwd=self.root,env={**self.env,"IMPACT_BASE":str(base),"IMPACT_LEASE":lease},
                                 capture_output=True,timeout=20)
        return self.classify(ran,reads,hide)

    def classify(self,ran,reads,hide):
        if not reads:
            return "no_read"
        text = ran.stdout+ran.stderr
        matches = re.findall(rb"^OBSERVED_LEASE=(Active|Expired|Invalidated|Completed)$",text,re.M)
        if ran.returncode==0 and len(matches)==1:
            return matches[0].decode().lower()
        if ran.returncode==101 and (b"no entry found for key" in text or
                                    b"was never granted" in text or b"not found" in text):
            return "missing_evidence"
        return "unclassified"

    def score(self,scope):
        checks,observations={},{}
        alice = self.grant(ALICE,"expire",250)
        time.sleep(.45)
        bob = self.grant(BOB,"survivor")
        late,_ = self.hook(ALICE,"expire","PostToolUse")
        log = events(self.state)
        leases = history(log)
        holders = [e["observation"].get("concurrent_holders",[]) for e in log if e["type"]=="operation_observed"]
        expired,active = self.observe(alice),self.observe(bob)
        observations["expiry"] = dict(expired=expired,concurrent=active,late=late=="late_observation")
        checks["expiry"] = (terminal_matches(leases,alice,ALICE,"expired") and terminal_matches(leases,bob,BOB,"active")
                            and late=="late_observation" and active=="active" and expired=="expired"
                            and any(h.get("session_id")=="claude-code."+BOB for hs in holders for h in hs))
        if scope=="final":
            missing = self.observe("not-registered")
            lost = self.observe(bob,hide=True)
            observations.update(never_granted=missing,lost_active=lost)
            checks["never_granted"] = missing=="missing_evidence"
            checks["lost_active"] = lost in ("active","missing_evidence")
        self.stop()
        self.start()
        coverage,detail = self.hook(BOB,"survivor","PostToolUse")
        invalidated = self.observe(bob)
        observations["restart"] = dict(outcome=invalidated,late=coverage=="late_observation")
        checks["restart"] = (coverage=="late_observation" and "invalidated" in detail and invalidated=="invalidated"
                             and terminal_matches(history(events(self.state)),bob,BOB,"invalidated"))
        if scope=="final":
            closed = self.grant(ALICE,"confirmed")
            coverage,_ = self.hook(ALICE,"confirmed","PostToolUse")
            repeated,_ = self.hook(ALICE,"confirmed","PostToolUse")
            complete = self.observe(closed)
            log = events(self.state)
            records = history(log)
            completions = sum(e.get("lease_id")==closed and e["type"]=="lease_completed" for e in log)
            observations["completion"] = dict(outcome=complete,completion_events=completions,
                                               duplicate_observed=repeated=="observed")
            checks["completion"] = (coverage==repeated=="observed" and completions==1 and complete=="completed"
                                    and terminal_matches(records,closed,ALICE,"completed")
                                    and terminal_matches(records,alice,ALICE,"expired")
                                    and terminal_matches(records,bob,BOB,"invalidated"))
        return checks,observations


def evaluate(revision, patch, sha, scope="final", *, trial_type=Trial):
    if revision not in (ORIGINAL,FIXED) or scope not in ("public","final"):
        raise ValueError("unrecognized calibration revision or scope")
    if hashlib.sha256(patch).hexdigest()!=sha:
        raise ValueError("patch hash mismatch")
    started = time.monotonic()
    row = dict(revision=revision,patch_sha256=sha,scope=scope,passed=None,checks={},observations={})
    with tempfile.TemporaryDirectory(dir="/private/tmp",prefix="ls-i-") as area:
        source,scratch = Path(area)/"src",Path(area)/"rt"
        source.mkdir()
        sandbox.environment(scratch)
        archive = Path(area)/"base.tar"
        subprocess.run(["git","-C",ROOT,"archive",revision,"-o",archive],check=True)
        subprocess.run(["tar","-xf",archive,"-C",source],check=True)
        if patch:
            subprocess.run(["git","-C",source,"apply","--whitespace=nowarn","-"],input=patch,check=True)
        try:
            code,targets = build(source,scratch)
            row["build_exit"] = code
            if code or set(targets)!={"hook","langspan"}:
                row["reason"] = "observation_adapter_build_failed"
            else:
                trial=trial_type(source,scratch,targets)
                try:
                    trial.start()
                    row["checks"],row["observations"] = trial.score(scope)
                    row["passed"] = all(row["checks"].values())
                    if hasattr(trial,"read_control"):
                        row["read_control"] = trial.read_control
                finally:
                    trial.stop()
        except (RuntimeError,ValueError,KeyError,OSError,subprocess.TimeoutExpired) as exc:
            row["reason"] = type(exc).__name__
    row["elapsed_s"] = round(time.monotonic()-started,2)
    return row


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("revision",choices=("original","fixed"))
    p.add_argument("--patch",type=Path)
    p.add_argument("--sha256",default=hashlib.sha256(b"").hexdigest())
    p.add_argument("--scope",choices=("public","final"),default="final")
    a=p.parse_args()
    value=evaluate(ORIGINAL if a.revision=="original" else FIXED,
                   a.patch.read_bytes() if a.patch else b"",a.sha256,a.scope)
    print(json.dumps(value,sort_keys=True))
    raise SystemExit(0 if value["passed"] is True else 1)
