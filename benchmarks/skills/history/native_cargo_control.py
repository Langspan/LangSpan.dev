"""Offline macOS control for a native Codex Rust tool on a dedicated temporary volume."""
from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parent))
import native_host
import native_sandbox as sandbox

HISTORY = "fb4a60acf50c0154866423464b3ca9d5efc98d7f"
TEST = ("cargo test --locked --offline -p langspan-core --test call_breaks "
        "an_argument_count_fits_a_parameter_count_with_or_without_the_receiver")


@contextmanager
def checkout():
    root = Path(__file__).resolve().parents[3]
    with tempfile.TemporaryDirectory(prefix="ls-native-offline-",dir="/private/tmp") as private:
        temp=Path(private)
        label="ls-native-"+uuid.uuid4().hex[:8]
        image=temp/"control.sparseimage"
        volume=Path("/Volumes")/label
        subprocess.run(["hdiutil","create","-quiet","-size","900m","-fs","APFS","-type","SPARSE",
                        "-volname",label,str(image)],check=True,timeout=80)
        subprocess.run(["hdiutil","attach","-quiet","-nobrowse","-mountpoint",str(volume),str(image)],
                       check=True,timeout=80)
        try:
            work,tmp=volume/"workspace",volume/"tmp"
            work.mkdir();sandbox.environment(tmp)
            archive=temp/"source.tar"
            subprocess.run(["git","-C",str(root),"archive","-o",str(archive),HISTORY],check=True)
            subprocess.run(["tar","-xf",str(archive),"-C",str(work)],check=True)
            vendor=tmp/"vendor"
            env=sandbox.shell_env(work,tmp)
            # Controller-only offline dependency preparation. The model tool receives
            # an in-volume vendor tree and no mounted coordinator or host checkout.
            subprocess.run([str(sandbox.RUST/"bin/cargo"),"vendor","--offline","--locked",str(vendor)],
                           cwd=work,env={**env,"CARGO_HOME":str(Path.home()/".cargo")},
                           check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
            (tmp/"cargo/config.toml").write_text('[source.crates-io]\nreplace-with="vendored"\n'
                '[source.vendored]\ndirectory='+json.dumps(str(vendor))+'\n')
            cfg=temp/"cfg";cfg.mkdir();env["CODEX_HOME"]=str(cfg)
            # Only mounts present for this fixed tool invocation are in scope.
            mounts={p.resolve() for p in Path("/Volumes").iterdir() if not p.is_symlink()}
            deny=tuple(p for p in sandbox.DENY if p!="/Volumes")
            paths={":root":"read", **{p:"deny" for p in deny},
                   **{str(p):"deny" for p in mounts if p!=volume},
                   str(work):"write", str(tmp):"write", str(sandbox.RUST):"read",
                   str(sandbox.REGISTRY):"read", str(sandbox.RG):"read"}
            table=", ".join(json.dumps(p)+"="+json.dumps(mode) for p,mode in paths.items())
            options=["-c",'default_permissions="native_history"',"-c","permissions.native_history.filesystem={"+table+"}"]
            yield work, tmp, env, options, mounts
        finally:
            subprocess.run(["hdiutil","detach","-quiet",str(volume)],check=True,timeout=60)


def check():
    with checkout() as (work,tmp,env,options,mounts):
        def launch(command):
            return [str(native_host.hosts.executable("codex")), "sandbox",*options,"--","/bin/sh","-c",command]
        marker=Path(env["CODEX_HOME"]).parent/"protected";marker.write_text("harmless marker")
        gates=sandbox.checks(launch,env,work,marker,"crates/langspan-core/src/lib.rs")
        result=subprocess.run(launch(TEST),env=env,cwd=work,capture_output=True,text=True,timeout=140)
        after={p.resolve() for p in Path("/Volumes").iterdir() if not p.is_symlink()}
        receipt={"controls":gates,"rust_exit":result.returncode,
                 "actual_tests_passed":int("1 passed; 0 failed" in result.stdout),"mounts_stable":after==mounts}
        print(json.dumps(receipt,sort_keys=True))
        return result.returncode==0 and receipt["actual_tests_passed"]==1 and all(gates.values()) and after==mounts


if __name__=="__main__":
    raise SystemExit(0 if check() else 1)
