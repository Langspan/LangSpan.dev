"""One preregistered native attempt in an APFS-cloned historical snapshot."""
import argparse
import difflib
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import time

import native_enroll
import native_host
import native_sandbox as sandbox

HERE=Path(__file__).resolve().parent
ROOT=HERE.parents[2]
TASKS = {
    "terminal": ("19701ad0cf97fb9ce09e0d6837edee27c7c78e07", "original", "terminal-design",
        "When LangSpan Live loses its controlling terminal it can keep consuming CPU. Make it exit promptly "
        "when the terminal disappears and preserve normal interactive input and cleanup. Start at src/cli/live.rs."),
    "performance": ("fb4a60acf50c0154866423464b3ca9d5efc98d7f", "original-performance", "performance-engineering",
        "Default coordinator status grows with completed write admissions. Keep ordinary status useful after "
        "a long session: list active admissions and preserve accurate per-owner counts of concluded work without "
        "returning the full inactive history. Reading status must not append an event. Start at crates/langspan-core/src."),
}


def source_dirs(directory, dirs):
    def cargo_cache(d):
        marker=Path(directory)/d/"CACHEDIR.TAG"
        return marker.is_file() and not marker.is_symlink() and marker.stat().st_size<1024 and (
            marker.read_bytes().startswith(b"Signature: 8a477f597d28d172789f06886806bc55") and
            (marker.parent/".rustc_info.json").is_file())
    return [d for d in dirs if d not in ("target",".git",".home","__pycache__") and not cargo_cache(d)]


def patch(original, work):
    old = {}; new = {}
    for base, dest in ((original,old),(work,new)):
        for directory, dirs, files in os.walk(base):
            dirs[:]=source_dirs(directory,dirs)
            for name in files:
                p=Path(directory)/name
                if p.is_symlink() or p.stat().st_size>2_000_000:
                    continue
                dest[p.relative_to(base).as_posix()]=p
    diff=[]
    for rel in sorted(old.keys()|new.keys()):
        a=old[rel].read_bytes() if rel in old else b""
        b=new[rel].read_bytes() if rel in new else b""
        if a!=b:
            diff.append(rel)
    return diff, "".join("".join(difflib.unified_diff(
        old[rel].read_text(errors="replace").splitlines(True) if rel in old else [],
        new[rel].read_text(errors="replace").splitlines(True) if rel in new else [],
        fromfile="a/"+rel if rel in old else "/dev/null",
        tofile="b/"+rel if rel in new else "/dev/null")) for rel in diff)


def risky(task, changed):
    relevant = ("src/", "crates/langspan-core/src/") if task=="terminal" else ("crates/langspan-core/src/",)
    manifests = {"Cargo.toml", "crates/langspan-core/Cargo.toml"}
    return any(path in manifests or (path.startswith(relevant) and path.endswith(".rs")
               and not ({"tests","test","benches","examples"} & set(Path(path).parts))
               and not Path(path).name.endswith("_test.rs") and Path(path).name != "tests.rs")
               for path in changed)


def run(root, host, task, arm, repeat, order):
    sha,base,skill,request=TASKS[task]
    key=f"{task}-{host}-{arm}-{repeat}"
    directory=root/key
    enrolled=json.loads((root/("enrollment-"+host+".json")).read_text())
    if not enrolled["enrolled"]:
        raise RuntimeError("host did not pass enrollment")
    work,tmp,config=native_enroll.prepare(directory,host)
    subprocess.run(["cp","-cR",root/base,work],check=True)
    args=(host,work,tmp,config)
    p=("Work on this actual offline Rust checkout using your native coding tools. Inspect, implement, "
       "and execute a focused Rust check before you finish. Cargo and rustc are on the tool PATH. "
       "You have only this local snapshot and the task. Do not contact any service.\n"+request)
    if task=="performance":
        p+="\nPublic wire contract:\n"+(HERE/"status_contract.md").read_text()
    if arm=="skill":
        p+="\nSelected playbook:\n"+subprocess.check_output(["git","-C",ROOT,"show",
            f"54cc8c8d:.agents/skills/{skill}/SKILL.md"],text=True)
    if arm=="evidence":
        p+="\nThe independently executed pre-edit diagnostic observed: "+(root/f"diagnostic-{task}.json").read_text()
    phases=[]
    logs=[]
    start=time.monotonic()
    result,log=native_host.invoke(*args,p,160 if arm=="checkpoint" else 240,30,.30 if arm=="checkpoint" else .50)
    phases.append(result); logs.append(log)
    (directory/"native-transcript.json").write_text(json.dumps(logs))
    changed,text=patch(root/base,work)
    risk=risky(task,changed)
    repair=blocked=False
    gate=None
    if arm=="checkpoint" and risk and not result["failure"]:
        from native_grade import diagnostic
        gate=diagnostic(task,work,tmp,config)
        blocked=gate.get("pass") is False
        if blocked and result["tools"]<30:
            remaining=min(80,240-result["elapsed_s"])
            if remaining>=1:
                repair=True
                res,log=native_host.invoke(*args,p+"\nIndependent integration check refused this candidate: "
                  +json.dumps(gate)+". Inspect the current files and repair them.",remaining,30-result["tools"],.20)
                phases.append(res);logs.append(log)
                (directory/"native-transcript.json").write_text(json.dumps(logs))
                changed,text=patch(root/base,work)
                gate=diagnostic(task,work,tmp,config)
    (directory/"candidate.patch").write_text(text)
    row=dict(run_id=key,host=host,task=task,arm=arm,repeat=repeat,order=order,original=sha,phases=phases,
             candidate_changed=bool(changed),changed_paths=changed,patch_sha256=hashlib.sha256(text.encode()).hexdigest(),
             checkpoint_triggered=arm=="checkpoint" and risk,checkpoint_refused=blocked,checkpoint_repair=repair,
             checkpoint_final=gate,intervened=0,violations=None)
    (directory/"attempt.json").write_text(json.dumps(row))
    print(key,[(r["failure"],r["tools"],r["usd"]) for r in phases],changed,flush=True)


if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("root",type=Path);p.add_argument("host",choices=["claude","codex"])
    p.add_argument("task",choices=TASKS);p.add_argument("arm",choices=["baseline","skill","evidence","checkpoint"])
    p.add_argument("repeat",type=int);p.add_argument("order",type=int);a=p.parse_args()
    os.umask(0o077);run(a.root,a.host,a.task,a.arm,a.repeat,a.order)
