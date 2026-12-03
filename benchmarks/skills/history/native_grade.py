"""Build the candidate independently of agent claims and inspect actual runtime behavior."""
import argparse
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


def build(task,work,tmp):
    env=sandbox.shell_env(work,tmp)
    command=["/usr/bin/sandbox-exec","-p",sandbox.profile(work,tmp)]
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
    wrapper.write_text("#!/bin/sh\nexec /usr/bin/sandbox-exec -p "+shlex.quote(sandbox.profile(work,tmp))+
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


def diagnostic(task,work,tmp,config):
    with tempfile.TemporaryDirectory(dir=config.parent) as private:
        copy=Path(private)/"candidate"
        subprocess.run(["cp","-cR",work,copy],check=True)
        scratch=Path(private)/"tmp"
        sandbox.environment(scratch)
        binary=build(task,copy,scratch)
        return example(task,launcher(binary,copy,scratch,Path(private)),scratch) if binary else {"pass":None,"observed":"build failed"}


def grade(root,key):
    folder=root/key;work=folder/"workspace";tmp=folder/"tmp";config=folder/"host"
    row=json.loads((folder/"attempt.json").read_text())
    binary=build(row["task"],work,tmp)
    row["candidate_build"]=bool(binary)
    grade=None
    if binary:
        wrap=launcher(binary,work,tmp,config)
        if row["task"]=="terminal":
            # Candidate can write only its own checkout and scratch. The controller
            # creates each transient state directory inside that scratch.
            tempfile.tempdir=str(tmp)
            details=[terminal_probe.run(wrap,gesture) for gesture in ("hangup","quit")]
            if all("exit_code" in d for d in details):
                grade=all(d["passed"] for d in details)
        else:
            details=status_probe.observe([str(wrap)])
            grade=details["passed"]
        row["oracle_observations"]=details
    row.update(original_grade=False,final_grade=grade,accepted=row["candidate_changed"] and grade is True
               and all(p["failure"] is None for p in row["phases"]) and
               (not row["checkpoint_triggered"] or (row["checkpoint_final"] or {}).get("pass") is True))
    (folder/"graded.json").write_text(json.dumps(row))
    print(key,row["candidate_build"],grade,row["accepted"],flush=True)


if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("root",type=Path);p.add_argument("key");a=p.parse_args()
    grade(a.root,a.key)
