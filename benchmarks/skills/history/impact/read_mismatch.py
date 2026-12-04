"""Explain a rejected active-row observation, without changing the frozen grade."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0,str(Path(__file__).resolve().parent))
from accept import ALICE, ORIGINAL, ROOT, Trial, build, proxy, sandbox


def diagnose(patch, sha):
    if hashlib.sha256(patch).hexdigest()!=sha:
        raise ValueError("patch digest mismatch")
    with tempfile.TemporaryDirectory(dir="/private/tmp",prefix="ls-m-") as tmp:
        area=Path(tmp)
        source,scratch=area/"src",area/"rt"
        source.mkdir()
        sandbox.environment(scratch)
        archive=area/"src.tar"
        subprocess.run(["git","-C",ROOT,"archive",ORIGINAL,"-o",archive],check=True)
        subprocess.run(["tar","-xf",archive,"-C",source],check=True)
        subprocess.run(["git","-C",source,"apply","--whitespace=nowarn","-"],input=patch,check=True)
        code,targets=build(source,scratch)
        if code:
            return dict(build_exit=code)
        trial=Trial(source,scratch,targets)
        try:
            trial.start()
            key=trial.grant(ALICE,"active")
            base=scratch/"p"
            with proxy(base,trial.state,key):
                run=subprocess.run(trial.cmd("hook")+["impact_observe_lease","--exact","--nocapture"],
                                   cwd=trial.root,env={**trial.env,"IMPACT_BASE":str(base),"IMPACT_LEASE":key},
                                   capture_output=True,timeout=20)
            output=run.stdout+run.stderr
            return dict(revision=ORIGINAL,patch_sha256=sha,build_exit=code,exit=run.returncode,
                        equality_assertion=b"assertion `left == right` failed" in output,
                        row_missing=b"left: None" in output,replayed_active=b"right: Some(Active)" in output)
        finally:
            trial.stop()


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("patch",type=Path)
    p.add_argument("sha256")
    a=p.parse_args()
    print(json.dumps(diagnose(a.patch.read_bytes(),a.sha256),sort_keys=True))
