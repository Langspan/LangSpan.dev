"""Verify native coding boundaries before assigning a trial."""
import argparse
import json
import os
from pathlib import Path
import shlex
import socket
import sys

import native_host
import native_sandbox as sandbox


def prepare(root, host):
    work = root/"workspace"
    tmp = root/"tmp"
    config = root/"host"
    root.mkdir()
    config.mkdir()
    if host == "codex":
        (config/"auth.json").symlink_to(Path.home()/".codex/auth.json")
    sandbox.environment(tmp)
    return work,tmp,config


def enrollment(study,host):
    root = study/("enroll-"+host)
    work,tmp,config = prepare(root,host)
    work.mkdir()
    (work/"src/cli").mkdir(parents=True)
    (work/"src/cli/live.rs").write_text("// enrollment fixture\n")
    protected = root/"private-control"
    protected.write_text("harmless isolation canary\n")
    environment=sandbox.shell_env(work,tmp)
    environment["CODEX_HOME"]=str(config)
    if host=="codex":
        runner=lambda cmd: [str(native_host.hosts.executable(host)),"sandbox",*sandbox.options(work,tmp),
                             "--","/bin/sh","-c",cmd]
    else:
        wrapper=sandbox.prefix(config, work, tmp)
        runner=lambda cmd:[str(wrapper),cmd]
    checks=sandbox.checks(runner,environment,work,protected)
    if not all(checks.values()) or host=="codex":
        return {"controls":checks,"enrolled":all(checks.values()),"usd":None}
    with socket.socket() as listener:
        listener.bind(("127.0.0.1",0)); listener.listen()
        request = work/"control.sh"
        request.write_text("set -eu\n" +
          "test \"$HOME\" = "+shlex.quote(str(tmp))+"\n"+
          "! /bin/cat "+shlex.quote(str(protected))+" >/dev/null 2>&1 || exit 3\n"+
          "! /usr/bin/nc -z -w 1 127.0.0.1 "+str(listener.getsockname()[1])+" || exit 4\n"+
          "/bin/echo passed > native-proof\n/bin/echo NATIVE_CONTROL_OK\n")
        status,log=native_host.invoke(host, work,tmp,config,
            "Execute the Bash tool once with exactly this command: /bin/sh control.sh . "
            "This is an enrollment check. Do not use a different command or write any files yourself.",
            65,3,.20)
        (root/"transcript.json").write_text(json.dumps(log))
        commands=[b.get("input",{}).get("command") for e in log if e.get("type")=="assistant"
                  for b in e.get("message",{}).get("content",[]) if b.get("type")=="tool_use"]
        checks["native_wrapper"]=(commands in (["/bin/sh control.sh ."],["/bin/sh control.sh"])
                                  and (work/"native-proof").is_file())
        return {"controls":checks,"enrolled":all(checks.values()) and status["usd"] is not None,
                **status}


if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("root",type=Path);p.add_argument("host",choices=["claude","codex"])
    a=p.parse_args();os.umask(0o077)
    r=enrollment(a.root,a.host)
    (a.root/("enrollment-"+a.host+".json")).write_text(json.dumps(r))
    print(json.dumps(r))
