"""Build the Codex and MCP integration test binaries in a fresh, confined historical source tree."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.path.insert(0,str(Path(__file__).resolve().parent))
from accept import FIXED, ORIGINAL, ROOT, Trial, sandbox


def check(revision, patch, sha, exercise=False):
    if hashlib.sha256(patch).hexdigest()!=sha or revision not in (ORIGINAL,FIXED):
        raise ValueError("invalid patch digest or revision")
    started=time.monotonic()
    with tempfile.TemporaryDirectory(dir="/private/tmp",prefix="ls-target-") as tmp:
        area=Path(tmp)
        source,scratch=area/"src",area/"rt"
        source.mkdir()
        sandbox.environment(scratch)
        archive=area/"src.tar"
        subprocess.run(["git","-C",ROOT,"archive",revision,"-o",archive],check=True)
        subprocess.run(["tar","-xf",archive,"-C",source],check=True)
        if patch:
            subprocess.run(["git","-C",source,"apply","--whitespace=nowarn","-"],input=patch,check=True)
        targets={}
        sdk=None
        executables={}
        for target in ("mcp","codex"):
            cmd=["/usr/bin/sandbox-exec","-p",sandbox.profile(source,scratch),"cargo","test","--no-run","--locked",
                 "--offline","--test",target,"--message-format=json"]
            try:
                run=subprocess.run(cmd,cwd=source,env=sandbox.shell_env(source,scratch),capture_output=True,timeout=420)
            except subprocess.TimeoutExpired:
                targets[target]=dict(exit=None,reason="timeout")
                continue
            errors=[]
            binary=False
            for line in run.stdout.splitlines():
                row=json.loads(line)
                t=row.get("target",{})
                if t.get("kind")==["bin"] and t.get("name")=="langspan" and row.get("executable"):
                    path=Path(row["executable"]).resolve()
                    if source/"target" in path.parents and path.is_file():
                        sdk=path
                if t.get("kind")==["test"] and t.get("name")==target and row.get("executable"):
                    exe=Path(row["executable"]).resolve()
                    binary=source/"target" in exe.parents and exe.is_file()
                    if binary:
                        executables[target]=exe
                msg=row.get("message",{})
                if msg.get("level")!="error":
                    continue
                for span in msg.get("spans",[]):
                    if span.get("is_primary") and span.get("file_name")==f"tests/{target}.rs":
                        errors.append(dict(line=span["line_start"],column=span["column_start"],
                                           unexpected_let="let" in msg.get("message","")))
            targets[target]=dict(exit=run.returncode,produced_binary=binary,primary_target_errors=errors)
        if exercise and sdk:
            cases={"codex":"a_native_patch_admits_the_entire_scope_and_duplicate_post_records_once",
                   "mcp":"stdio_operations_share_daemon_state_and_preserve_retry_and_conflict_results"}
            trial=Trial(source,scratch,{**executables,"langspan":sdk})
            for target,exe in executables.items():
                ran=subprocess.run(trial.cmd(target)+["--exact",cases[target],"--test-threads=1"],
                                   cwd=trial.root,env=trial.env,capture_output=True,timeout=100)
                text=ran.stdout+ran.stderr
                targets[target]["case"]=cases[target]
                targets[target]["test_exit"]=ran.returncode
                targets[target]["executed_one"]=b"running 1 test" in text
                targets[target]["missing_lease_key"]=b"no entry found for key" in text
                targets[target]["one_passed"]=ran.returncode==0 and b"1 passed; 0 failed" in text
        return dict(revision=revision,patch_sha256=sha,targets=targets,seconds=round(time.monotonic()-started,2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("revision",choices=("original","fixed"))
    p.add_argument("--patch",type=Path)
    p.add_argument("--sha256",default=hashlib.sha256(b"").hexdigest())
    p.add_argument("--exercise",action="store_true",help="run the two changed completion cases")
    a=p.parse_args()
    receipt=check(ORIGINAL if a.revision=="original" else FIXED,
                  a.patch.read_bytes() if a.patch else b"",a.sha256,a.exercise)
    print(json.dumps(receipt,sort_keys=True))
    raise SystemExit(0 if all(t.get("produced_binary") and t["exit"]==0 and (not a.exercise or t.get("one_passed"))
                              for t in receipt["targets"].values()) else 1)
