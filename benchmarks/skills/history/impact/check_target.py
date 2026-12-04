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
from accept import FIXED, ORIGINAL, ROOT, sandbox


def check(revision, patch, sha):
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
                if t.get("kind")==["test"] and t.get("name")==target and row.get("executable"):
                    exe=Path(row["executable"]).resolve()
                    binary=source/"target" in exe.parents and exe.is_file()
                msg=row.get("message",{})
                if msg.get("level")!="error":
                    continue
                for span in msg.get("spans",[]):
                    if span.get("is_primary") and span.get("file_name")==f"tests/{target}.rs":
                        errors.append(dict(line=span["line_start"],column=span["column_start"],
                                           unexpected_let="let" in msg.get("message","")))
            targets[target]=dict(exit=run.returncode,produced_binary=binary,primary_target_errors=errors)
        return dict(revision=revision,patch_sha256=sha,targets=targets,seconds=round(time.monotonic()-started,2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("revision",choices=("original","fixed"))
    p.add_argument("--patch",type=Path)
    p.add_argument("--sha256",default=hashlib.sha256(b"").hexdigest())
    a=p.parse_args()
    receipt=check(ORIGINAL if a.revision=="original" else FIXED,
                  a.patch.read_bytes() if a.patch else b"",a.sha256)
    print(json.dumps(receipt,sort_keys=True))
    raise SystemExit(0 if all(t.get("produced_binary") and t["exit"]==0
                              for t in receipt["targets"].values()) else 1)
