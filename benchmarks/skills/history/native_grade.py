"""Build the candidate independently of agent claims and inspect actual runtime behavior."""
import argparse
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import pty
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
import termios

import native_sandbox as sandbox
import status_probe
import terminal_probe

HERE=Path(__file__).resolve().parent


def build(task,work,tmp,original):
    env=sandbox.shell_env(work,tmp)
    # Preserve the dependency registry spelling used by the pristine prewarm. Only
    # public crate sources, the two Cargo cache-lock files and original archive
    # are readable. No controller home, credentials or peer tree is granted.
    cargo=Path.home()/".cargo"
    env["CARGO_HOME"]=str(cargo)
    reads="(allow file-read-data (subpath "+json.dumps(str(original))+") " + " ".join(
        "(literal "+json.dumps(str(cargo/name))+")" for name in (".package-cache",".package-cache-mutate")) + ")"
    command=["/usr/bin/sandbox-exec","-p",sandbox.profile(work,tmp)+reads]
    if task=="terminal":
        packages=["langspan","langspan-core","langspan-graph"]
        flags=["--bin","langspan"]
        binary=work/"target/debug/langspan"
    else:
        packages=["langspan-core"]
        flags=["-p","langspan-core","--example","history_status"]
        examples=work/"crates/langspan-core/examples"
        examples.mkdir(exist_ok=True)
        shutil.copyfile(HERE/"status_driver.rs",examples/"history_status.rs")
        binary=work/"target/debug/examples/history_status"
    # Copied dependency products came exclusively from the original archive. Rebuild
    # every first-party crate even if Cargo accepts archival mtimes on a cloned target.
    with (tmp/"grader-build.log").open("wb") as log:
        for pkg in packages:
            proc=subprocess.run(command+["cargo","clean","-p",pkg],cwd=work,env=env,stdout=log,stderr=log,timeout=60)
            if proc.returncode: return None
        proc=subprocess.run(command+["cargo","build","--locked","--offline",*flags],cwd=work,env=env,
                            stdout=log,stderr=log,timeout=420)
    return binary if proc.returncode==0 and binary.is_file() else None


def launcher(binary,work,tmp,config):
    wrapper=config/"graded-candidate"
    constrained = (sandbox.profile(work,tmp) + "(deny process-exec)(allow process-exec (literal "
                   + json.dumps(str(binary)) + "))(deny file-write* (subpath " + json.dumps(str(work)) + "))")
    wrapper.write_text("#!/bin/sh\nexec /usr/bin/env -i LANG=C TERM=xterm-256color LANGSPAN_AUTOSTART=off "
                       + "PATH=/usr/bin:/bin HOME="+shlex.quote(str(tmp))+" TMPDIR="+shlex.quote(str(tmp))
                       + " /usr/bin/sandbox-exec -p "+shlex.quote(constrained)+
                       " "+shlex.quote(str(binary))+" \"$@\"\n")
    wrapper.chmod(0o700)
    return wrapper


def terminal_example(binary,tmp):
    with tempfile.TemporaryDirectory(dir=tmp) as directory:
        master,slave=pty.openpty()
        fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack("HHHH",4,16,0,0))
        child=subprocess.Popen([binary,"--state-dir",directory,"live"],cwd=directory,stdin=slave,
                               stdout=slave,stderr=slave,start_new_session=True,
                               env={"LANGSPAN_AUTOSTART":"off","TERM":"xterm-256color"})
        try:
            terminal_probe.wait_for(master,b"Resize",child)
            os.close(master);master=None
            try: status=child.wait(timeout=3)
            except subprocess.TimeoutExpired: status=None
            return {"pass":status==0,"observed":"small terminal disconnected","exit":status}
        except (OSError,ValueError):
            return {"pass":None,"observed":"measurement missing"}
        finally:
            if master is not None: os.close(master)
            os.close(slave)
            if child.poll() is None: child.kill()
            child.wait()


def example(task,wrapper,tmp):
    if task=="terminal": return terminal_example(wrapper,tmp)
    case=[(12,"active")]+[(4,"completed") for _ in range(17)]
    out=subprocess.check_output([wrapper],input=json.dumps(case)+"\n",text=True,cwd=tmp,
                                stderr=subprocess.DEVNULL,timeout=30)
    wire=json.loads(out)["outcome"]
    leases=len(wire["state"]["leases"])
    counts=wire.get("summary",{}).get("closed_admissions",{})
    return {"pass":leases==1 and counts=={"s4":17},"requested_closed":17,"listed":leases,"closed_counts":counts}


@contextmanager
def rebuild(task,participant,root):
    from native_run import TASKS, patch, source_dirs
    original=root/TASKS[task][1]
    paths,text=patch(original,participant)
    with tempfile.TemporaryDirectory(dir=root) as private:
        config=Path(private)
        work=config/"candidate"
        subprocess.run(["cp","-cR",original,work],check=True)
        if text:
            subprocess.run(["git","apply","--whitespace=nowarn","--allow-empty","-"],
                           input=text.encode(),cwd=work,check=True,capture_output=True)
        if patch(original,work)!=(paths,text):
            raise ValueError("source reconstruction mismatch")
        for directory,dirs,names in os.walk(participant):
            dirs[:]=source_dirs(directory,dirs)
            for n in names:
                f=Path(directory)/n
                r=work/f.relative_to(participant)
                if f.is_symlink() or r.is_symlink():
                    if not(r.is_symlink() and f.is_symlink() and os.readlink(f)==os.readlink(r)):
                        raise ValueError("changed symlink outside text patch")
                elif not r.exists() or f.stat().st_size != r.stat().st_size or f.read_bytes()!=r.read_bytes():
                    raise ValueError("candidate source differs from reconstruction")
        scratch=config/"tmp"
        sandbox.environment(scratch)
        binary=build(task,work,scratch,original)
        if not binary:
            shutil.copyfile(scratch/"grader-build.log",participant.parent/"independent-build.log")
        yield binary,work,scratch,config


def diagnostic(task,work,tmp,config):
    with rebuild(task,work,work.parent.parent) as (binary,copy,scratch,private):
        return example(task,launcher(binary,copy,scratch,private),scratch) if binary else {"pass":None,"observed":"build failed"}


def grade(root,key):
    folder=root/key
    row=json.loads((folder/"attempt.json").read_text())
    grade=None
    row["violations"]=None
    from native_run import TASKS,patch
    import hashlib
    row["changed_paths"],delta=patch(root/TASKS[row["task"]][1],folder/"workspace")
    row["candidate_changed"]=bool(row["changed_paths"])
    row["patch_sha256"]=hashlib.sha256(delta.encode()).hexdigest()
    (folder/"source.patch").write_text(delta)
    with rebuild(row["task"],folder/"workspace",root) as (binary,work,tmp,config):
        row["candidate_build"]=bool(binary)
        if binary:
            retained=folder/"graded-binary"
            if retained.exists(): retained.unlink()
            os.link(binary,retained)
            if row["task"]=="terminal":
                with tempfile.TemporaryDirectory(prefix="lsn-",dir="/private/tmp") as state:
                    wrap=launcher(binary,work,Path(state),config)
                    old=tempfile.tempdir
                    try:
                        tempfile.tempdir=state
                        details=[terminal_probe.run(wrap,gesture) for gesture in ("hangup","quit")]
                    finally:
                        tempfile.tempdir=old
                if all("exit_code" in d for d in details):
                    grade=all(d["passed"] for d in details)
            else:
                wrap=launcher(binary,work,tmp,config)
                details=status_probe.observe([str(wrap)])
                grade=details["passed"]
            row["oracle_observations"]=details
    submitted=all(p["failure"] is None for p in row["phases"])
    admitted=not row["checkpoint_triggered"] or (row["checkpoint_final"] or {}).get("pass") is True
    delivered=False if not (submitted and row["candidate_changed"] and admitted) else grade
    row.update(original_grade=False,final_grade=grade,submitted=submitted,
               attributable_candidate=row["candidate_changed"] and grade is not None,
               oracle_unavailable=None if grade is not None else ("build failure" if not binary else "missing observation"),
               accepted=delivered)
    (folder/"graded.json").write_text(json.dumps(row))
    print(key,row["candidate_build"],grade,row["accepted"],flush=True)


if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("root",type=Path);p.add_argument("key");a=p.parse_args()
    grade(a.root,a.key)
